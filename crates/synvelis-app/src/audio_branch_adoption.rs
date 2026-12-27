//! One local, rendered, same-source `AudioClip` adoption preview. This does
//! not grant the generic comparison engine an asset-availability port.

use std::{io::Read, path::Path};

use ruviform_io_file::rooted::{FollowMode, RelativePath, RootedDir};
use sha2::{Digest as _, Sha256};
use synvelis_project::{Clip, PlaybackMapping, SourceState};
use synvelis_workspace::variant_diff::{
    VariantDiffIntent, VariantDiffViewAction, apply_variant_diff_action,
};

use super::super::{variant_diff_dispatch_err, variant_diff_reject_err};
use super::{
    A11ySpec, Basis, CellValue, ComponentSpec, ComponentVisualState, ErrorBody, Project,
    SynvelisApp, TableSpec, Value, VariantDiffInput, VariantDiffViewState, key,
    project_variant_diff, reject,
};
use crate::app::project_mutation_gate;

pub(super) struct Preview {
    intent: VariantDiffIntent,
    before: Clip,
    after: Clip,
    root: RootedDir,
    source_bytes: u64,
}

fn intent(input: &VariantDiffInput, confirm: bool) -> Result<VariantDiffIntent, ErrorBody> {
    let mut state = VariantDiffViewState::default();
    let view = project_variant_diff(input, &state);
    let target = input.context.right.clone();
    let action = if confirm {
        VariantDiffViewAction::Adopt { target }
    } else {
        VariantDiffViewAction::AdoptPreview { target }
    };
    apply_variant_diff_action(&mut state, &view, &input.authority, &action)
        .map_err(variant_diff_reject_err)?
        .ok_or_else(|| reject("The current comparison cannot be adopted."))
}

// Use the existing scratch adoption itself to calculate consequences. Only
// the selected ordinary clip's mute, placement and source window may differ;
// all other live values and all sibling variant sets must be identical.
fn consequence(
    app: &SynvelisApp,
    basis: &Basis,
    input: &VariantDiffInput,
) -> Result<(Clip, Clip), ErrorBody> {
    let live = app.workspace.session().project();
    if input.context.variant_set != basis.set
        || input.context.left != basis.adopted
        || input.context.project_revision != basis.revision
    {
        return Err(reject("The comparison is no longer current."));
    }
    let mut simulated = app
        .ui
        .variant_diff
        .engine
        .adopt_preview(live, &input.authority, &intent(input, false)?)
        .map_err(|error| variant_diff_dispatch_err(&error))?;
    let before = live
        .clips
        .get(&basis.clip)
        .ok_or_else(|| reject("The selected audio clip is no longer available."))?;
    let after = simulated
        .clips
        .get(&basis.clip)
        .ok_or_else(|| reject("The candidate does not preserve the selected audio clip."))?
        .clone();
    let set = live
        .variant_sets
        .get(&basis.set)
        .ok_or_else(|| reject("The selected variant set is no longer available."))?;
    let candidate_set = simulated
        .variant_sets
        .get(&basis.set)
        .ok_or_else(|| reject("The preview does not preserve the selected set."))?;
    if candidate_set.adopted != input.context.right.branch
        || set.branches.len() != candidate_set.branches.len()
        || set.branches.iter().any(|(id, branch)| {
            *id != set.adopted
                && *id != input.context.right.branch
                && candidate_set.branches.get(id) != Some(branch)
        })
    {
        return Err(reject("The preview changes other branch identities."));
    }
    // Initial ordinary profile: same lane, source, timeline domain and
    // natural playback. No stretch/loop remapping or source replacement.
    if before.id != after.id
        || before.lane_id != after.lane_id
        || before.source_id != after.source_id
        || before.playback.mapping != PlaybackMapping::Natural
        || after.playback.mapping != before.playback.mapping
        || std::mem::discriminant(&before.placement.anchor)
            != std::mem::discriminant(&after.placement.anchor)
        || std::mem::discriminant(&before.placement.extent)
            != std::mem::discriminant(&after.placement.extent)
        || (before.playback.source_region != after.playback.source_region
            && before.placement.extent == after.placement.extent)
        || *before == after
    {
        return Err(reject(
            "Only an existing same-source mute, trim or move candidate can be adopted here.",
        ));
    }
    simulated.clips.insert(basis.clip, before.clone());
    simulated.variant_sets.insert(basis.set, set.clone());
    if &simulated != live {
        return Err(reject("The candidate changes more than the selected clip."));
    }
    Ok((before.clone(), after))
}

fn source_proof(root: &RootedDir, live: &Project, clip: &Clip) -> Result<u64, ErrorBody> {
    let source = live
        .sources
        .get(&clip.source_id)
        .filter(|source| source.state >= SourceState::Verified)
        .ok_or_else(|| reject("The selected ordinary audio source is not verified."))?;
    let asset = live
        .assets
        .get(&source.asset_id)
        .filter(|asset| asset.digest.eq_ignore_ascii_case(&source.content_digest))
        .ok_or_else(|| reject("The selected source/asset digest does not agree."))?;
    let hex = asset
        .digest
        .strip_prefix("sha256:")
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| reject("Same-source branches require a verified SHA-256 original."))?
        .to_ascii_lowercase();
    let relative = RelativePath::new(&format!("media/blobs/sha256/{hex}"))
        .map_err(|error| reject(error.to_string()))?;
    let file = root
        .open_regular(&relative, FollowMode::NoFollow)
        .map_err(|error| reject(format!("Cannot open the selected original: {error}")))?;
    let expected = file
        .info()
        .byte_len
        .filter(|len| *len > 0)
        .ok_or_else(|| reject("The selected original has no measured bytes."))?;
    let mut reader = file.into_file().take(expected.saturating_add(1));
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut count = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| reject(error.to_string()))?;
        if read == 0 {
            break;
        }
        count = count.saturating_add(read as u64);
        hasher.update(&buffer[..read]);
    }
    if count != expected || format!("{:x}", hasher.finalize()) != hex {
        return Err(reject(
            "The selected original bytes do not match the verified source digest.",
        ));
    }
    Ok(count)
}

fn root(app: &SynvelisApp) -> Result<RootedDir, ErrorBody> {
    let path = app
        .bundle_path
        .as_ref()
        .ok_or_else(|| reject("No selected local bundle."))?;
    RootedDir::open(Path::new(path)).map_err(|error| reject(error.to_string()))
}

pub(super) fn verify_source(
    app: &SynvelisApp,
    before: &Clip,
    after: &Clip,
) -> Result<(RootedDir, u64), ErrorBody> {
    let root = root(app)?;
    let live = app.workspace.session().project();
    if before.source_id != after.source_id
        || before.playback.mapping != PlaybackMapping::Natural
        || after.playback.mapping != PlaybackMapping::Natural
    {
        return Err(reject(
            "Only ordinary same-source natural playback is supported.",
        ));
    }
    if live
        .frozen_tracks
        .values()
        .any(|binding| binding.artifact_source == before.source_id)
    {
        return Err(reject(
            "Frozen artifact clips are not ordinary source branch candidates.",
        ));
    }
    let source_bytes = source_proof(&root, live, before)?;
    // Existing player resolver checks the playable media profile. Its
    // byte verification is independent of this local rooted proof.
    let media = Path::new(
        app.bundle_path
            .as_ref()
            .ok_or_else(|| reject("No selected local bundle."))?,
    )
    .join("media");
    let (_, _, frames, _) =
        synvelis_player::resolver::open_verified(live, before.source_id, &media)
            .map_err(|error| reject(format!("The selected original is not playable: {error}")))?;
    let frames = frames
        .value()
        .ok_or_else(|| reject("The source length is not declared."))?;
    for clip in [before, after] {
        let range = clip.playback.source_region;
        if range.start().value() < 0
            || !u64::try_from(range.end().value()).is_ok_and(|end| end <= frames)
        {
            return Err(reject(
                "The clip source window exceeds the verified original.",
            ));
        }
    }
    Ok((root, source_bytes))
}

fn row<T: serde::Serialize + PartialEq>(
    rows: &mut Vec<Vec<Option<CellValue>>>,
    name: &str,
    before: &T,
    after: &T,
) {
    if before != after {
        // These typed Project values serialize without fallible user-defined
        // formatters. Values retain their stored anchor/window units.
        let text = |value: String| Some(CellValue::Text(value));
        rows.push(vec![
            text(name.into()),
            text(serde_json::json!(before).to_string()),
            text(serde_json::json!(after).to_string()),
        ]);
    }
}

impl Preview {
    pub(super) fn prepare(
        app: &SynvelisApp,
        basis: &Basis,
        input: &VariantDiffInput,
    ) -> Result<Self, ErrorBody> {
        project_mutation_gate(app.workspace.session(), "adopting an audio branch")?;
        let (before, after) = consequence(app, basis, input)?;
        let (root, source_bytes) = verify_source(app, &before, &after)?;
        Ok(Self {
            intent: intent(input, true)?,
            before,
            after,
            root,
            source_bytes,
        })
    }

    pub(super) fn table(&self) -> ComponentSpec {
        let mut rows = Vec::new();
        row(&mut rows, "muted", &self.before.muted, &self.after.muted);
        row(
            &mut rows,
            "anchor",
            &self.before.placement.anchor,
            &self.after.placement.anchor,
        );
        row(
            &mut rows,
            "extent",
            &self.before.placement.extent,
            &self.after.placement.extent,
        );
        row(
            &mut rows,
            "source_region",
            &self.before.playback.source_region,
            &self.after.playback.source_region,
        );
        ComponentSpec::Table(TableSpec {
            key: key("audio-branches.adopt-consequence"),
            columns: vec!["Field".into(), "Before".into(), "After".into()],
            rows,
            selection: None,
            visual: ComponentVisualState::default(),
            a11y: A11ySpec {
                label: Some("Exact configured adoption preview (read-only)".into()),
                ..A11ySpec::default()
            },
        })
    }

    pub(super) fn confirm(
        self,
        app: &mut SynvelisApp,
        basis: &Basis,
        input: &VariantDiffInput,
        epoch: u64,
    ) -> Result<Value, ErrorBody> {
        project_mutation_gate(app.workspace.session(), "adopting an audio branch")?;
        let fresh = Self::prepare(app, basis, input)?;
        if fresh.before != self.before
            || fresh.after != self.after
            || fresh.intent != self.intent
            || fresh.source_bytes != self.source_bytes
            || fresh
                .root
                .dir_identity()
                .map_err(|e| reject(e.to_string()))?
                != self
                    .root
                    .dir_identity()
                    .map_err(|e| reject(e.to_string()))?
        {
            return Err(reject(
                "The exact local adoption preview is no longer current.",
            ));
        }
        // The owning surface has already consumed its actual rendered
        // Confirm action and taken this preview. A caller cannot provide
        // this ticket via the mounted action route.
        let ticket = format!("native-audio-branch-adopt:{epoch:016x}");
        app.variant_diff_run_adopt(&input.authority, &self.intent, Some(ticket))
    }
}
