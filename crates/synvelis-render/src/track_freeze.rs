//! Read-only preparation of a dependency-closed track freeze cut.
//!
//! This slice verifies inputs, not derived PCM or a live replacement.
//! It neither renders a post-fader stem nor mutates the original track.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use ruviform_audio_core::AudioFormat;
use ruviform_exec::CancellationToken;
use synvelis_player::EngineConfig;
use synvelis_player::error::ResolveError;
use synvelis_player::lowering::{NodeContent, plan_playbacks};
use synvelis_project::{
    AutomationTimeScope, ClipId, ConnectionKind, ControlOwner, ParameterRole, PlaybackMapping,
    PortDirection, PortOwner, PortRole, Project, ProjectController, ProjectRevision,
    RoutingConnectionId, SourceId, StripId, TrackId, controller::ProjectBaselineIdentity,
};

use crate::prepare::open_source;
use crate::snapshot::RenderSnapshot;

mod artifact;
mod pcm;

pub use artifact::{
    FreezeStageError, FreezeWavReceipt, FreezeWavRecipeId, FreezeWavSnapshot, VerifiedFreezeWav,
};

/// Why a closed-cut preparation or recheck did not succeed.
#[derive(Debug)]
pub enum FreezeError {
    /// Cancellation prevented an input pin or recheck.
    Cancelled,
    /// Track or its unique authored strip is absent.
    MissingTrackStrip,
    /// The track already owns an explicit frozen binding.
    AlreadyFrozen,
    /// The strip does not currently carry signal to the master.
    Inaudible,
    /// The graph is not a closed cut with one direct, unconverted main route.
    OpenRouting,
    /// Nonempty insert chains require verified offline state and tail evidence.
    ProcessorEvidenceRequired,
    /// A bake outside the certified selected-strip zero-delay post-cut domain.
    BakedControlEvidenceRequired,
    /// The track has an authored live-input/recording declaration.
    LiveInputDeclaration,
    /// Active comp projections need their own interval/transition proof.
    ActiveComp,
    /// The supported cut has no active audio clips.
    NoClips,
    /// The clip cannot be represented by one exact natural playback window.
    UnsupportedClip(ClipId),
    /// The expected engine format is not supported by current routing.
    EngineFormat,
    /// The pinned asset cannot be verified and reopened.
    Source {
        /// Affected logical media source.
        source: SourceId,
        /// Typed reason from the production resolver.
        error: ResolveError,
    },
    /// Source has an incompatible shape or no usable declared frame count.
    SourceGeometry(SourceId),
    /// The live revision, authored input, or reopened source facts changed.
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SourcePin {
    digest: String,
    format: AudioFormat,
    frames: u64,
}

/// A prepared single-track post-chain/pre-fader cut, without a rendered artifact.
///
/// The first supported slice is simple audio clips, empty insert chain,
/// no active comp or authored monitor declaration, and one direct
/// main route to master. Fader and pan remain live: this is never a
/// post-fader stem. The private frozen original is retained for a later
/// producer; preparation does not add undo history or touch a store.
pub struct FreezeIntent {
    snapshot: RenderSnapshot,
    baseline: ProjectBaselineIdentity,
    track: TrackId,
    strip: StripId,
    main: RoutingConnectionId,
    engine: EngineConfig,
    end_frame: u64,
    sources: BTreeMap<SourceId, SourcePin>,
}

impl FreezeIntent {
    /// Pin the selected cut and verify the exact original source bytes.
    /// This pre-existing intent admission can hash the entire original blob;
    /// the finite I/O profile of [`Self::stage_wav`] starts only afterward.
    ///
    /// # Errors
    /// Rejects a non-closed cut, unsupported content or engine, corrupt
    /// or unavailable media, or cancellation.
    pub fn prepare(
        controller: &ProjectController,
        media_root: impl Into<PathBuf>,
        track: TrackId,
        engine: EngineConfig,
        cancel: &CancellationToken,
    ) -> Result<Self, FreezeError> {
        checkpoint(cancel)?;
        let snapshot = RenderSnapshot::freeze(controller, media_root);
        let project = &snapshot.project;
        if !certified_post_cut_bake(project, track) {
            return Err(FreezeError::BakedControlEvidenceRequired);
        }
        if project.frozen_tracks.contains_key(&track) {
            return Err(FreezeError::AlreadyFrozen);
        }
        let (strip, main) = closed_route(project, track, u32::from(engine.channels))?;
        if engine.sample_rate == 0 || engine.block_frames == 0 || !matches!(engine.channels, 1 | 2)
        {
            return Err(FreezeError::EngineFormat);
        }
        let clips = clip_sources(project, track)?;
        let ids: BTreeSet<_> = clips.values().copied().collect();
        let sources = ids
            .into_iter()
            .map(|id| {
                let pin = pin_source(&snapshot, id, cancel)?;
                if pin.format.sample_rate.get() != engine.sample_rate
                    || pin.format.layout.channels() != u32::from(engine.channels)
                {
                    return Err(FreezeError::SourceGeometry(id));
                }
                Ok((id, pin))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let end_frame = covered_end(project, &engine, &clips, &sources)?;
        checkpoint(cancel)?;
        Ok(Self {
            snapshot,
            baseline: controller.baseline_identity(),
            track,
            strip,
            main,
            engine,
            end_frame,
            sources,
        })
    }

    /// Reject edits, foreign/reloaded controller baselines, and source byte drift.
    /// This pre-existing check may hash whole original blobs without the
    /// bounded stage's per-source cap; staged receipts have a separate check.
    ///
    /// # Errors
    /// A stale live project, cancelled check, or changed/unreadable source
    /// cannot authorize a later apply. The caller still needs an atomic
    /// revision check when the future undoable operation actually commits.
    pub fn recheck(
        &self,
        controller: &ProjectController,
        cancel: &CancellationToken,
    ) -> Result<(), FreezeError> {
        checkpoint(cancel)?;
        self.check_project(controller)?;
        for (source, pin) in &self.sources {
            if pin_source(&self.snapshot, *source, cancel)? != *pin {
                return Err(FreezeError::Stale);
            }
        }
        checkpoint(cancel)
    }

    fn check_project(&self, controller: &ProjectController) -> Result<(), FreezeError> {
        if !self.baseline.matches(controller)
            || controller.live_revision() != self.revision()
            || controller.live() != &self.snapshot.project
        {
            return Err(FreezeError::Stale);
        }
        Ok(())
    }

    /// Track the prepared cut belongs to.
    #[must_use]
    pub fn track(&self) -> TrackId {
        self.track
    }

    /// Stable strip whose post-chain/pre-fader signal is required.
    #[must_use]
    pub fn strip(&self) -> StripId {
        self.strip
    }

    /// Stable downstream main edge, kept outside the frozen signal.
    #[must_use]
    pub fn main_connection(&self) -> RoutingConnectionId {
        self.main
    }

    /// Pinned live project revision.
    #[must_use]
    pub fn revision(&self) -> ProjectRevision {
        self.snapshot.ids.live_revision
    }

    /// Pinned rate, channel layout, and processing block geometry.
    #[must_use]
    pub fn engine(&self) -> EngineConfig {
        self.engine
    }

    /// Exclusive end of the from-zero render interval, before any tail.
    #[must_use]
    pub fn end_frame(&self) -> u64 {
        self.end_frame
    }

    /// Verified original media digest for a source inside this cut.
    #[must_use]
    pub fn source_digest(&self, source: SourceId) -> Option<&str> {
        self.sources.get(&source).map(|pin| pin.digest.as_str())
    }
}

fn checkpoint(cancel: &CancellationToken) -> Result<(), FreezeError> {
    if cancel.is_cancelled() {
        Err(FreezeError::Cancelled)
    } else {
        Ok(())
    }
}

// The isolated renderer only publishes the raw pre-tap output. The ordinary
// player/export paths independently apply these two internal post-cut controls.
// Keep the existing refusal for all other baked authorities, and for graphs
// with processors until their latency/dependency boundary is certified here.
fn certified_post_cut_bake(project: &Project, track: TrackId) -> bool {
    if project.baked_automation.is_empty() {
        return true;
    }
    let Some(strip) = project.routing.strip_of_track(track) else {
        return false;
    };
    project.routing.processors.is_empty()
        && project.baked_automation.keys().all(|id| {
            project.control.targets.get(id).is_some_and(|target| {
                target.owner == ControlOwner::Strip(strip.id)
                    && target.time_scope == AutomationTimeScope::ProjectMusical
                    && matches!(target.role, ParameterRole::Fader | ParameterRole::Pan)
                    && target.capability.is_none()
            })
        })
}

fn closed_route(
    project: &Project,
    track: TrackId,
    channels: u32,
) -> Result<(StripId, RoutingConnectionId), FreezeError> {
    let routing = &project.routing;
    let mut matches = routing
        .strips
        .values()
        .filter(|s| s.owner == synvelis_project::StripOwner::Track(track));
    let strip = matches.next().ok_or(FreezeError::MissingTrackStrip)?;
    if !project.tracks.contains_key(&track) || matches.next().is_some() {
        return Err(FreezeError::MissingTrackStrip);
    }
    if project.monitoring.tracks.contains_key(&track) {
        return Err(FreezeError::LiveInputDeclaration);
    }
    let master = routing
        .buses
        .get(&routing.master)
        .ok_or(FreezeError::OpenRouting)?
        .strip;
    let chain = routing
        .chains
        .get(&strip.chain)
        .ok_or(FreezeError::OpenRouting)?;
    if !chain.processors.is_empty() {
        return Err(FreezeError::ProcessorEvidenceRequired);
    }
    if !routing.audible_strips(&project.control).contains(&strip.id) {
        return Err(FreezeError::Inaudible);
    }
    let mut main = None;
    for link in routing.connections.values().filter(|link| link.enabled) {
        let from = routing
            .ports
            .get(&link.source)
            .ok_or(FreezeError::OpenRouting)?;
        let to = routing
            .ports
            .get(&link.destination)
            .ok_or(FreezeError::OpenRouting)?;
        let from_strip = routing.strip_of_port(from);
        let to_strip = routing.strip_of_port(to);
        if to_strip == Some(strip.id) {
            return Err(FreezeError::OpenRouting);
        }
        if from_strip != Some(strip.id) {
            continue;
        }
        if link.kind != ConnectionKind::Main
            || link.channel_map.is_some()
            || from.owner != PortOwner::Strip(strip.id)
            || from.direction != PortDirection::Output
            || from.role != PortRole::Main
            || to.owner != PortOwner::Strip(master)
            || to.direction != PortDirection::Input
            || to.role != PortRole::Main
            || main.replace(link.id).is_some()
        {
            return Err(FreezeError::OpenRouting);
        }
    }
    let main = main.ok_or(FreezeError::OpenRouting)?;
    // The renderer builds a private track-to-master cut, not the whole mixer.
    // Ignore unrelated port layouts, but require the full declared geometry
    // of both endpoints, including their unused input/output ports.
    if routing.ports.values().any(|port| {
        matches!(port.owner, PortOwner::Strip(id) if id == strip.id || id == master)
            && port.channels != channels
    }) {
        return Err(FreezeError::EngineFormat);
    }
    Ok((strip.id, main))
}

fn clip_sources(
    project: &Project,
    track: TrackId,
) -> Result<BTreeMap<ClipId, SourceId>, FreezeError> {
    let lanes: BTreeSet<_> = project
        .lanes
        .values()
        .filter(|lane| lane.track_id == track)
        .map(|lane| lane.id)
        .collect();
    if project
        .comp
        .take_groups
        .values()
        .any(|group| group.active_comp_id.is_some() && lanes.contains(&group.owner_lane_id))
    {
        return Err(FreezeError::ActiveComp);
    }
    if let Some(clip) = project
        .smpte_smf_clips
        .values()
        .find(|clip| lanes.contains(&clip.lane_id))
    {
        return Err(FreezeError::UnsupportedClip(clip.id));
    }
    let clips = project
        .clips
        .values()
        .filter(|clip| !clip.muted && lanes.contains(&clip.lane_id))
        .map(|clip| {
            if !matches!(&clip.playback.mapping, PlaybackMapping::Natural)
                || project.midi_sources.contains_key(&clip.source_id)
            {
                return Err(FreezeError::UnsupportedClip(clip.id));
            }
            Ok((clip.id, clip.source_id))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    if clips.is_empty() {
        Err(FreezeError::NoClips)
    } else {
        Ok(clips)
    }
}

fn pin_source(
    snapshot: &RenderSnapshot,
    source: SourceId,
    cancel: &CancellationToken,
) -> Result<SourcePin, FreezeError> {
    checkpoint(cancel)?;
    let open = open_source(&snapshot.project, source, &snapshot.media_root)
        .map_err(|error| FreezeError::Source { source, error })?;
    checkpoint(cancel)?;
    let frames = open
        .declared_frames
        .get()
        .copied()
        .filter(|frames| *frames > 0)
        .ok_or(FreezeError::SourceGeometry(source))?;
    Ok(SourcePin {
        digest: open.digest,
        format: open.canonical,
        frames,
    })
}

fn covered_end(
    project: &Project,
    engine: &EngineConfig,
    clips: &BTreeMap<ClipId, SourceId>,
    sources: &BTreeMap<SourceId, SourcePin>,
) -> Result<u64, FreezeError> {
    let (plans, _) = plan_playbacks(
        project,
        &|id| sources.get(&id).map(|pin| pin.format),
        engine,
    );
    let mut remaining = clips.clone();
    let mut end = 0;
    for plan in plans {
        let NodeContent::Clip(clip) = plan.content else {
            continue;
        };
        if !clips.contains_key(&clip) {
            continue;
        }
        let pin = sources
            .get(&plan.source_id)
            .ok_or(FreezeError::UnsupportedClip(clip))?;
        let w = plan.window;
        if remaining.remove(&clip) != Some(plan.source_id)
            || plan.loop_window.is_some()
            || plan.fade.is_some()
            || w.engine_len == 0
            || w.source_len != w.engine_len
            || w.source_start
                .checked_add(w.source_len)
                .is_none_or(|last| last > pin.frames)
        {
            return Err(FreezeError::UnsupportedClip(clip));
        }
        end = end.max(
            w.engine_start
                .checked_add(w.engine_len)
                .ok_or(FreezeError::UnsupportedClip(clip))?,
        );
    }
    if let Some((clip, _)) = remaining.first_key_value() {
        return Err(FreezeError::UnsupportedClip(*clip));
    }
    Ok(end)
}
