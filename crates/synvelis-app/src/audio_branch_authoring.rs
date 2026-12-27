//! Mounted, typed candidate authoring for one selected ordinary local audio
//! clip. Uses the existing immutable branch store and adapter operations;
//! no generic `ProjectOp` or caller-supplied branch mutation crosses the view.

use std::path::Path;

use synvelis_project::{
    Clip, ClipId, PlaybackMapping, ProjectOp, SourceState,
    snapshot::{SnapshotCancel, SnapshotResolver},
    variant::{
        AudioClipAdapter, BranchContentRef, BranchEditOp, BranchEditOpIntent,
        DirectoryBranchContentStore, DomainAdapter, VariantScope, add_branch, decode_candidate,
        edit_branch_op, fork_variant_set, scope_digest,
    },
};

use super::{
    Basis, BranchPin, ErrorBody, Project, Selection, SynvelisApp, Value, adoption, json, pin,
    reject,
};
use crate::app::project_mutation_gate;

// This is a cheap projection predicate, not a claim that the bytes have
// been observed. Every authoring command verifies the actual original.
pub(super) fn ordinary(project: &Project, clip: ClipId) -> bool {
    project.clips.get(&clip).is_some_and(|clip| {
        clip.playback.mapping == PlaybackMapping::Natural
            && !project.midi_sources.contains_key(&clip.source_id)
            && !project
                .frozen_tracks
                .values()
                .any(|binding| binding.artifact_source == clip.source_id)
            && project.sources.get(&clip.source_id).is_some_and(|source| {
                source.state >= SourceState::Verified
                    && project.assets.get(&source.asset_id).is_some_and(|asset| {
                        asset.digest.eq_ignore_ascii_case(&source.content_digest)
                            && asset.digest.strip_prefix("sha256:").is_some_and(|hex| {
                                hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                            })
                    })
            })
    })
}

fn store(app: &SynvelisApp) -> Result<DirectoryBranchContentStore, ErrorBody> {
    // The same standard bundle content path used by VariantDiffEngine.
    let path = app
        .bundle_path
        .as_ref()
        .ok_or_else(|| reject("No selected local bundle."))?;
    Ok(DirectoryBranchContentStore::for_bundle(Path::new(path)))
}

fn current_clip<'a>(app: &'a SynvelisApp, selected: &Selection) -> Result<&'a Clip, ErrorBody> {
    let session = app.workspace.session();
    if !selected.baseline.matches(session.controller()) || selected.revision != session.revision() {
        return Err(reject("The selected AudioClip revision is stale."));
    }
    let project = session.project();
    if !ordinary(project, selected.clip) {
        return Err(reject("Select an ordinary verified audio clip."));
    }
    let clip = &project.clips[&selected.clip];
    let scope = VariantScope::AudioClip {
        clip: selected.clip,
    };
    AudioClipAdapter::new()
        .validate_scope(project, &scope)
        .map_err(|e| reject(e.to_string()))?;
    Ok(clip)
}

fn mutation_gate(app: &SynvelisApp, selected: &Selection) -> Result<(), ErrorBody> {
    project_mutation_gate(app.workspace.session(), "authoring an audio alternative")?;
    let project = app.workspace.session().project();
    // The existing audio adapter checks open recording on its scoped lane.
    AudioClipAdapter::new()
        .preflight_adopt(
            project,
            project,
            &VariantScope::AudioClip {
                clip: selected.clip,
            },
        )
        .map_err(|e| reject(e.to_string()))
}

fn candidate_clip(app: &SynvelisApp, basis: &Basis, fixed: &BranchPin) -> Result<Clip, ErrorBody> {
    let project = app.workspace.session().project();
    let set = project
        .variant_sets
        .get(&basis.set)
        .ok_or_else(|| reject("The selected set is missing."))?;
    if set.scope != (VariantScope::AudioClip { clip: basis.clip })
        || set.adopted == fixed.branch
        || pin(set, set.adopted).as_ref() != Some(&basis.adopted)
    {
        return Err(reject(
            "Only a fixed non-adopted candidate of the selected set can be edited.",
        ));
    }
    let branch = set
        .branches
        .get(&fixed.branch)
        .filter(|branch| branch.content.revision() == fixed.revision)
        .ok_or_else(|| reject("The selected candidate pin is stale."))?;
    let BranchContentRef::Captured {
        scope_digest: expected_scope,
        ..
    } = &branch.content
    else {
        return Err(reject(
            "The selected candidate has no immutable captured payload.",
        ));
    };
    let candidate =
        decode_candidate(&store(app)?, &branch.content).map_err(|e| reject(e.to_string()))?;
    if scope_digest(&candidate, &set.scope).map_err(|e| reject(e.to_string()))? != *expected_scope {
        return Err(reject("The candidate scope digest is inconsistent."));
    }
    let before = project
        .clips
        .get(&basis.clip)
        .ok_or_else(|| reject("The selected clip is missing."))?;
    let after = candidate
        .clips
        .get(&basis.clip)
        .ok_or_else(|| reject("The candidate does not preserve the selected clip."))?;
    let source = project
        .sources
        .get(&before.source_id)
        .ok_or_else(|| reject("The selected source is missing."))?;
    if before.id != after.id
        || before.lane_id != after.lane_id
        || before.source_id != after.source_id
        || !ordinary(project, basis.clip)
        || after.playback.mapping != PlaybackMapping::Natural
        || candidate.sources.get(&before.source_id) != Some(source)
        || candidate.assets.get(&source.asset_id) != project.assets.get(&source.asset_id)
    {
        return Err(reject(
            "Only an existing same-source ordinary audio candidate can be edited.",
        ));
    }
    Ok(after.clone())
}

pub(super) fn candidate_muted(app: &SynvelisApp, basis: &Basis, fixed: &BranchPin) -> Option<bool> {
    candidate_clip(app, basis, fixed)
        .ok()
        .map(|clip| clip.muted)
}

pub(super) fn create(app: &mut SynvelisApp, selected: &Selection) -> Result<Value, ErrorBody> {
    mutation_gate(app, selected)?;
    let clip = current_clip(app, selected)?;
    adoption::verify_source(app, clip, clip)?;
    let scope = VariantScope::AudioClip {
        clip: selected.clip,
    };
    let mut store = store(app)?;
    let adapter = AudioClipAdapter::new();
    let controller = app.workspace.session_mut().controller_mut();
    // The owner, clip and exact adopted revision were bound to the
    // rendered action. Never choose an arbitrary parent or another set.
    let (set_id, candidate, created) = if let Some(basis) = &selected.existing {
        let set = controller
            .live()
            .variant_sets
            .get(&basis.set)
            .ok_or_else(|| reject("The selected set is missing."))?;
        if set.scope != scope || pin(set, set.adopted).as_ref() != Some(&basis.adopted) {
            return Err(reject("The adopted parent pin is stale."));
        }
        let receipt = add_branch(
            controller,
            &adapter,
            &mut store,
            &SnapshotResolver::new(),
            basis.set,
            basis.adopted.branch,
            &SnapshotCancel::new(),
        )
        .map_err(|e| reject(e.to_string()))?;
        (receipt.variant_set, receipt.branch, false)
    } else {
        let receipt = fork_variant_set(
            controller,
            &adapter,
            &mut store,
            &SnapshotResolver::new(),
            scope,
            &SnapshotCancel::new(),
        )
        .map_err(|e| reject(e.to_string()))?;
        (receipt.variant_set, receipt.candidate, true)
    };
    let set = &controller.live().variant_sets[&set_id];
    // Both existing operations guarantee these exact new identities.
    Ok(json!({"status":"applied","created":created,"set":set_id,
        "adopted":pin(set,set.adopted),"candidate":pin(set,candidate),
        "revision":controller.live_revision(),"undo_steps":1}))
}

pub(super) fn edit(
    app: &mut SynvelisApp,
    selected: &Selection,
    fixed: &BranchPin,
    muted: bool,
) -> Result<Value, ErrorBody> {
    mutation_gate(app, selected)?;
    let before = current_clip(app, selected)?;
    let basis = selected
        .existing
        .as_ref()
        .ok_or_else(|| reject("The selected set is missing."))?;
    let candidate = candidate_clip(app, basis, fixed)?;
    if candidate.muted == muted {
        return Err(reject("The rendered candidate mute choice is stale."));
    }
    adoption::verify_source(app, before, &candidate)?;
    let mut store = store(app)?;
    let controller = app.workspace.session_mut().controller_mut();
    // The generic engine can also edit adopted branches. Keep this local
    // facade's non-adopted guard explicit immediately before dispatch.
    let set = &controller.live().variant_sets[&basis.set];
    if set.adopted == fixed.branch || pin(set, fixed.branch).as_ref() != Some(fixed) {
        return Err(reject("The candidate pin is stale or adopted."));
    }
    let receipt = edit_branch_op(
        controller,
        &AudioClipAdapter::new(),
        &mut store,
        &BranchEditOpIntent {
            variant_set: basis.set,
            branch: fixed.branch,
            expected_branch_revision: fixed.revision,
            op: BranchEditOp::Project(ProjectOp::SetClipMuted {
                clip_id: basis.clip,
                muted,
            }),
        },
    )
    .map_err(|e| reject(e.to_string()))?;
    let set = &controller.live().variant_sets[&receipt.variant_set];
    Ok(
        json!({"status":"applied","edited":true,"set":receipt.variant_set,
        "candidate":pin(set,receipt.branch),"muted":muted,"revision":receipt.project_revision,"undo_steps":1}),
    )
}
