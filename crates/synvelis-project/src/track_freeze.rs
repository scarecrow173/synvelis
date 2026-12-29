//! Persisted v1 track-freeze authority. Only closed, natural audio cuts with
//! empty insert chains are supported by this version. The original authoring
//! entities remain the source of truth; the binding selects a verified derived
//! source for the track's pre-fader input.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::controller::ProjectRevision;
use crate::error::Error;
use crate::freeze_wav::{FREEZE_WAV_MAX_BYTES, FREEZE_WAV_MAX_FRAMES, FreezeWavFacts};
use crate::id::{AssetId, ProjectId, RoutingConnectionId, SourceId, StripId, TrackId};
use crate::placement::PlaybackMapping;
use crate::project::{AssetDigest, Clip, DigestKind, Lane, Project, SourceState};
use crate::routing::{
    ChannelStrip, ConnectionKind, PortDirection, PortOwner, PortRole, RoutingConnection,
    SemanticPort,
};
use crate::snapshot::ContentDigest;
use crate::tempo::TickTimeMapping;

/// Maximum active natural clips in a version-one freeze.
pub const FREEZE_MAX_CLIPS: usize = 64;
/// Maximum total decoded input samples (including channels).
pub const FREEZE_MAX_INPUT_SAMPLES: u64 = 2_097_152;
/// Maximum producer block size.
pub const FREEZE_MAX_BLOCK_FRAMES: usize = 1024;
/// Maximum complete original bytes per captured source.
pub const FREEZE_SOURCE_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Maximum complete original bytes across one frozen cut.
pub const FREEZE_SOURCE_TOTAL_MAX_BYTES: usize = 32 * 1024 * 1024;

/// The exact authored cut rendered by a version-one freeze producer.
/// Revision is provenance, not a claim that later unrelated edits invalidate
/// a valid frozen signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreezeCutV1 {
    /// Project identity.
    pub project: ProjectId,
    /// Selected track, not a synthetic timeline clip.
    pub track: TrackId,
    /// Track strip whose fader remains live.
    pub strip: StripId,
    /// Closed direct main route.
    pub main: RoutingConnectionId,
    /// Original revision rendered.
    pub revision: ProjectRevision,
    /// Version of the producer lowering recipe.
    pub lowering_version: u32,
    /// Block size used by the producer, pinned in the recipe.
    pub block_frames: u64,
}

/// Pinned original input used by the freeze producer. A strong digest of the
/// actual complete bytes remains independent of any weak legacy source
/// address, and is re-checked before explicitly restoring the original.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreezeInputPin {
    /// SHA-256 of the actual immutable original bytes.
    pub digest: ContentDigest,
    /// Decoded original frames per channel under the cut's format.
    pub frames: u64,
}

/// A verified derived media binding, not a render cache or plugin-state
/// snapshot. The source/asset are ordinary project media roots; the
/// original authored clips and routing remain intact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenTrack {
    /// Fixed cut provenance and downstream live fader boundary.
    pub cut: FreezeCutV1,
    /// Current cut authoring must hash to this exact identity.
    pub authoring: ContentDigest,
    /// Exact version-one producer recipe identity.
    pub recipe: ContentDigest,
    /// Strong original input pins, by stable `SourceId`.
    pub inputs: BTreeMap<SourceId, FreezeInputPin>,
    /// Derived source registered into the same Project media roots.
    pub artifact_source: SourceId,
    /// Complete encoded and decoded output identity.
    pub output: FreezeWavFacts,
    /// The SHA-256 address of the derived source; must agree with the output.
    pub artifact_digest: ContentDigest,
}

fn invalid(detail: &'static str) -> Error {
    Error::Validation(detail.into())
}

struct ClosedCut<'a> {
    strip: &'a ChannelStrip,
    route: &'a RoutingConnection,
    ports: Vec<&'a SemanticPort>,
}

fn closed_cut<'a>(
    project: &'a Project,
    cut: &FreezeCutV1,
    channels: u32,
) -> Result<ClosedCut<'a>, Error> {
    let routing = &project.routing;
    let strip = routing
        .strip_of_track(cut.track)
        .filter(|strip| strip.id == cut.strip)
        .ok_or_else(|| invalid("frozen track strip changed"))?;
    if project.monitoring.tracks.contains_key(&cut.track) {
        return Err(invalid("frozen track cannot gain a monitor declaration"));
    }
    let chain = routing
        .chains
        .get(&strip.chain)
        .ok_or_else(|| invalid("frozen track insert chain absent"))?;
    if !chain.processors.is_empty() {
        return Err(invalid("frozen v1 track cannot gain inserts"));
    }
    let master = routing
        .buses
        .get(&routing.master)
        .ok_or_else(|| invalid("frozen track master absent"))?
        .strip;
    let mut main = None;
    for link in routing.connections.values().filter(|link| link.enabled) {
        let source = routing
            .ports
            .get(&link.source)
            .ok_or_else(|| invalid("frozen track routing source absent"))?;
        let destination = routing
            .ports
            .get(&link.destination)
            .ok_or_else(|| invalid("frozen track routing destination absent"))?;
        let from_strip = routing.strip_of_port(source);
        let to_strip = routing.strip_of_port(destination);
        if to_strip == Some(strip.id) {
            return Err(invalid("frozen track cannot gain an incoming route"));
        }
        if from_strip != Some(strip.id) {
            continue;
        }
        if link.id != cut.main
            || link.kind != ConnectionKind::Main
            || link.channel_map.is_some()
            || source.owner != PortOwner::Strip(strip.id)
            || source.direction != PortDirection::Output
            || source.role != PortRole::Main
            || destination.owner != PortOwner::Strip(master)
            || destination.direction != PortDirection::Input
            || destination.role != PortRole::Main
            || main.replace(link).is_some()
        {
            return Err(invalid("frozen track main route changed or cut opened"));
        }
    }
    let main = main.ok_or_else(|| invalid("frozen track main route absent"))?;
    if routing.ports.values().any(|port| {
        matches!(port.owner, PortOwner::Strip(id) if id == strip.id || id == master)
            && port.channels != channels
    }) {
        return Err(invalid("frozen track channel geometry changed"));
    }
    let ports = routing
        .ports
        .values()
        .filter(|port| port.owner == PortOwner::Strip(strip.id) || port.id == main.destination)
        .collect();
    Ok(ClosedCut {
        strip,
        route: main,
        ports,
    })
}

#[derive(Clone, Copy, Serialize)]
struct Window {
    engine_start: u64,
    engine_len: u64,
    source_start: u64,
    source_len: u64,
}

fn natural_window(clip: &Clip, mapping: &TickTimeMapping, rate: u32) -> Result<Window, Error> {
    let resolved = clip
        .placement
        .resolve(&clip.playback, Some(mapping), rate)?;
    if resolved.mapping != PlaybackMapping::Natural {
        return Err(invalid("frozen v1 track requires natural media playback"));
    }
    let start = resolved.media_span.start().value();
    let end = resolved.media_span.end().value();
    let lead = if start < 0 {
        u64::try_from(start.checked_neg().ok_or(Error::Overflow)?).map_err(|_| Error::Overflow)?
    } else {
        0
    };
    let len = u64::try_from(end.checked_sub(start).ok_or(Error::Overflow)?)
        .map_err(|_| Error::Overflow)?
        .checked_sub(lead)
        .filter(|len| *len > 0)
        .ok_or_else(|| invalid("frozen track natural window is empty"))?;
    let source_start = u64::try_from(resolved.source_start.value())
        .map_err(|_| Error::Overflow)?
        .checked_add(lead)
        .ok_or(Error::Overflow)?;
    Ok(Window {
        engine_start: u64::try_from(start.max(0)).map_err(|_| Error::Overflow)?,
        engine_len: len,
        source_start,
        source_len: len,
    })
}

type SourceIdentity<'a> = (SourceId, AssetId, &'a str, &'a str);

#[derive(Serialize)]
struct AuthoredCut<'a> {
    project: ProjectId,
    track: TrackId,
    strip_id: StripId,
    main: RoutingConnectionId,
    lowering_version: u32,
    block_frames: u64,
    sample_rate: u32,
    channels: u16,
    frames: u64,
    lane_order: &'a [crate::id::LaneId],
    lanes: Vec<&'a Lane>,
    clips: Vec<&'a Clip>,
    strip: &'a ChannelStrip,
    route: &'a RoutingConnection,
    ports: Vec<&'a SemanticPort>,
    source_identity: Vec<SourceIdentity<'a>>,
    inputs: &'a BTreeMap<SourceId, FreezeInputPin>,
    windows: Vec<(crate::id::ClipId, Window)>,
}

/// Independently re-derive the fixed authored cut and existing v1 recipe
/// identity using the pinned original facts, without opening any media path.
/// Cosmetic names, post-cut controls, unrelated tracks, source save-state
/// progression, and tempo edits that leave the selected clip windows intact
/// do not invalidate a freeze. Changed original content or cut does.
///
/// # Errors
/// A changed/open cut, unsupported authored content, pin mismatch, geometry
/// drift, overflow, or inability to encode the canonical identity.
pub fn freeze_cut_identity(
    project: &Project,
    cut: &FreezeCutV1,
    output: &FreezeWavFacts,
    inputs: &BTreeMap<SourceId, FreezeInputPin>,
) -> Result<(ContentDigest, ContentDigest), Error> {
    freeze_cut_identity_v1(project, cut, output, inputs, false)
}

// The only historical variant is the optional Solo Safe bit introduced
// after Freeze V1. It is a post-cut routing policy, not raw audio. All
// other authored material and the producer recipe remain identical.
fn freeze_cut_identity_v1(
    project: &Project,
    cut: &FreezeCutV1,
    output: &FreezeWavFacts,
    inputs: &BTreeMap<SourceId, FreezeInputPin>,
    legacy_solo_safe: bool,
) -> Result<(ContentDigest, ContentDigest), Error> {
    if cut.project != project.project_id
        || cut.lowering_version != 1
        || cut.block_frames == 0
        || cut.block_frames > FREEZE_MAX_BLOCK_FRAMES as u64
        || output.frames == 0
        || output.frames > FREEZE_WAV_MAX_FRAMES
        || output.byte_len == 0
        || output.byte_len > FREEZE_WAV_MAX_BYTES
        || output.sample_rate == 0
        || !matches!(output.channels, 1 | 2)
    {
        return Err(invalid("unsupported frozen v1 cut identity"));
    }
    let track = project
        .tracks
        .get(&cut.track)
        .ok_or_else(|| invalid("frozen track absent"))?;
    let closed = closed_cut(project, cut, u32::from(output.channels))?;
    let lanes: Vec<_> = project
        .lanes
        .values()
        .filter(|lane| lane.track_id == cut.track)
        .collect();
    let lane_ids: BTreeSet<_> = lanes.iter().map(|lane| lane.id).collect();
    if project
        .comp
        .take_groups
        .values()
        .any(|group| group.active_comp_id.is_some() && lane_ids.contains(&group.owner_lane_id))
        || project
            .smpte_smf_clips
            .values()
            .any(|clip| lane_ids.contains(&clip.lane_id))
    {
        return Err(invalid("frozen v1 track cannot gain a comp or SMPTE clip"));
    }
    let clips: Vec<_> = project
        .clips
        .values()
        .filter(|clip| lane_ids.contains(&clip.lane_id))
        .collect();
    // ClipGain is a pre-cut source transform. Until isolated Freeze
    // applies and qualifies it, never seal or reuse a dry original cut.
    if clips
        .iter()
        .any(|clip| crate::control::clip_gain::target_of(project, clip.id).is_some())
    {
        return Err(invalid(
            "ClipGain is not yet qualified for the Freeze pre-cut",
        ));
    }
    let active: Vec<_> = clips.iter().copied().filter(|clip| !clip.muted).collect();
    if active.is_empty() || active.len() > FREEZE_MAX_CLIPS {
        return Err(invalid("frozen v1 active clip budget changed"));
    }

    let (windows, recipe) = recipe_windows(project, cut, output, inputs, &active)?;
    let source_identity = input_identities(project, inputs)?;
    let mut strip = (*closed.strip).clone();
    // False is omitted by the existing strip wire representation,
    // preserving all pre-Solo-Safe and default V1 authoring identities.
    // True is used only to re-derive the exact older material on read.
    strip.solo_safe = legacy_solo_safe;
    let authored = AuthoredCut {
        project: cut.project,
        track: cut.track,
        strip_id: cut.strip,
        main: cut.main,
        lowering_version: cut.lowering_version,
        block_frames: cut.block_frames,
        sample_rate: output.sample_rate,
        channels: output.channels,
        frames: output.frames,
        lane_order: &track.lane_ids,
        lanes,
        clips,
        strip: &strip,
        route: closed.route,
        ports: closed.ports,
        source_identity,
        inputs,
        windows,
    };
    let mut material = b"synvelis/track-freeze/authoring/v1\0".to_vec();
    material.extend(serde_json::to_vec(&authored).map_err(|e| Error::Validation(e.to_string()))?);
    Ok((ContentDigest::sha256(&material), recipe))
}

fn recipe_windows(
    project: &Project,
    cut: &FreezeCutV1,
    output: &FreezeWavFacts,
    inputs: &BTreeMap<SourceId, FreezeInputPin>,
    active: &[&Clip],
) -> Result<(Vec<(crate::id::ClipId, Window)>, ContentDigest), Error> {
    let mut recipe = b"synvelis/track-freeze/wav/v1\0".to_vec();
    for id in [
        cut.project.raw(),
        cut.track.raw(),
        cut.strip.raw(),
        cut.main.raw(),
    ] {
        recipe.extend_from_slice(&id.to_le_bytes());
    }
    recipe.extend_from_slice(&cut.lowering_version.to_le_bytes());
    recipe.extend_from_slice(&output.sample_rate.to_le_bytes());
    recipe.extend_from_slice(&output.channels.to_le_bytes());
    recipe.extend_from_slice(&cut.block_frames.to_le_bytes());
    recipe.extend_from_slice(&output.frames.to_le_bytes());
    recipe.extend_from_slice(&(active.len() as u64).to_le_bytes());
    let mapping = TickTimeMapping::new(&project.tempo_map)?;
    let mut windows = Vec::with_capacity(active.len());
    let mut original_ids = BTreeSet::new();
    let mut covered = 0u64;
    let mut samples = 0u64;
    for &clip in active {
        let pin = inputs
            .get(&clip.source_id)
            .ok_or_else(|| invalid("frozen original pin absent"))?;
        let window = natural_window(clip, &mapping, output.sample_rate)?;
        if pin.frames == 0
            || window
                .source_start
                .checked_add(window.source_len)
                .is_none_or(|end| end > pin.frames)
        {
            return Err(invalid("frozen original frame bounds changed"));
        }
        covered = covered.max(
            window
                .engine_start
                .checked_add(window.engine_len)
                .ok_or(Error::Overflow)?,
        );
        samples = samples
            .checked_add(
                window
                    .source_len
                    .checked_mul(u64::from(output.channels))
                    .ok_or(Error::Overflow)?,
            )
            .ok_or(Error::Overflow)?;
        if samples > FREEZE_MAX_INPUT_SAMPLES {
            return Err(invalid("frozen original sample budget changed"));
        }
        recipe.extend_from_slice(&clip.id.raw().to_le_bytes());
        recipe.extend_from_slice(&clip.source_id.raw().to_le_bytes());
        recipe.extend_from_slice(pin.digest.as_bytes());
        for value in [
            pin.frames,
            window.engine_start,
            window.engine_len,
            window.source_start,
            window.source_len,
        ] {
            recipe.extend_from_slice(&value.to_le_bytes());
        }
        windows.push((clip.id, window));
        original_ids.insert(clip.source_id);
    }
    if covered != output.frames || original_ids.len() != inputs.len() {
        return Err(invalid("frozen original extent or source set changed"));
    }

    Ok((windows, ContentDigest::sha256(&recipe)))
}

fn input_identities<'a>(
    project: &'a Project,
    inputs: &BTreeMap<SourceId, FreezeInputPin>,
) -> Result<Vec<SourceIdentity<'a>>, Error> {
    inputs
        .iter()
        .map(|(&id, pin)| {
            let source = project
                .sources
                .get(&id)
                .filter(|source| source.state >= SourceState::Verified)
                .ok_or_else(|| invalid("frozen original source absent or unverified"))?;
            let asset = project
                .assets
                .get(&source.asset_id)
                .ok_or_else(|| invalid("frozen original asset absent"))?;
            match AssetDigest::parse(&source.content_digest).kind() {
                DigestKind::Sha256 => {
                    let strong = source
                        .content_digest
                        .to_ascii_lowercase()
                        .parse::<ContentDigest>()
                        .map_err(Error::Validation)?;
                    if strong != pin.digest {
                        return Err(invalid("frozen original strong content identity changed"));
                    }
                }
                DigestKind::Crc32Fold => (),
                DigestKind::Opaque => {
                    return Err(invalid(
                        "frozen original content identity is not resolvable",
                    ));
                }
            }
            Ok((
                id,
                source.asset_id,
                source.content_digest.as_str(),
                asset.digest.as_str(),
            ))
        })
        .collect::<Result<_, Error>>()
}

impl FrozenTrack {
    /// Check the binding selected for playback or explicit restoration.
    /// Unfreeze retains the media, so even a valid candidate can be obsolete.
    /// The caller still has to verify the media bytes.
    ///
    /// # Errors
    /// The track selected another binding, was unfrozen, or the cut is invalid.
    pub fn validate_selected_for(&self, project: &Project) -> Result<(), Error> {
        if project.frozen_tracks.get(&self.cut.track) != Some(self) {
            return Err(invalid("freeze binding is no longer selected"));
        }
        self.validate_for(project)
    }

    /// Recheck the persisted cut, original metadata, recipe and derived
    /// media address. This deliberately performs no filesystem reads.
    ///
    /// # Errors
    /// Invalid authoring identity, cut/recipe, or missing/mismatched media
    /// metadata. A matching record alone does not authorize playback.
    pub fn validate_for(&self, project: &Project) -> Result<(), Error> {
        if self.inputs.contains_key(&self.artifact_source) {
            return Err(invalid(
                "frozen track artifact cannot be its original input",
            ));
        }
        let source = project
            .sources
            .get(&self.artifact_source)
            .filter(|source| source.state >= SourceState::Verified)
            .ok_or_else(|| invalid("frozen derived source absent or unverified"))?;
        let asset = project
            .assets
            .get(&source.asset_id)
            .ok_or_else(|| invalid("frozen derived asset absent"))?;
        let address = self.artifact_digest.to_string();
        if source.content_digest != address
            || asset.digest != address
            || self.artifact_digest.as_bytes() != &self.output.wav_sha256
        {
            return Err(invalid("frozen derived media address mismatch"));
        }
        let (authoring, recipe) =
            freeze_cut_identity(project, &self.cut, &self.output, &self.inputs)?;
        if recipe != self.recipe {
            return Err(invalid(
                "frozen authored cut or recipe identity changed; unfreeze first",
            ));
        }
        if authoring != self.authoring {
            // Older V1 producers after the Solo Safe addition hashed the
            // true bit. Do not discard those verified artifacts: accept
            // only that precise alternative authored digest, with the
            // same strict validated cut, original pins and recipe.
            let (legacy, legacy_recipe) =
                freeze_cut_identity_v1(project, &self.cut, &self.output, &self.inputs, true)?;
            if legacy != self.authoring || legacy_recipe != self.recipe {
                return Err(invalid(
                    "frozen authored cut or recipe identity changed; unfreeze first",
                ));
            }
        }
        Ok(())
    }
}

/// Validate the metadata and authored cut under the common Project oracle.
pub(crate) fn validate_registry(project: &Project) -> Result<(), Error> {
    let mut sources = BTreeSet::new();
    for (&track, state) in &project.frozen_tracks {
        if track != state.cut.track
            || !sources.insert(state.artifact_source)
            || project
                .clips
                .values()
                .any(|clip| clip.source_id == state.artifact_source)
            || project.comp.regions.values().any(|region| {
                matches!(
                    &region.candidate,
                    crate::comp::CompCandidateRef::ExistingSource { source_id, .. }
                        if *source_id == state.artifact_source
                )
            })
            || project
                .recording
                .takes
                .values()
                .any(|take| take.source_id == state.artifact_source)
        {
            return Err(invalid(
                "frozen track owner or exclusive derived source identity mismatch",
            ));
        }
        state.validate_for(project)?;
    }
    Ok(())
}
