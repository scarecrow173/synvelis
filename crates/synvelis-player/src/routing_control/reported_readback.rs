//! Finite read-only host-accepted parameter report provenance.
//! No producer timestamp, delivery receipt, or source inference is minted.
use std::collections::BTreeMap;

use ruviform_audio_plugin_bridge::ParamValueObservation;
use ruviform_media_core::ClockEpochId;
use ruviform_plugin_core::{CapabilityGeneration, ParameterEnumerationStatus};
use synvelis_project::{ParameterTargetId, ProjectRevision};

const MAX_REPORTED_TARGETS: usize = 4096;

/// Why the current initial-publication report cannot be used.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PluginReadbackBlock {
    /// No attached current surface, Project revision or graph contract.
    StaleSurface,
    /// The actual active generation is not the attached one.
    InactiveGeneration,
    /// This handle does not have a verified initial parameter publication.
    UnsupportedInitialPublication,
    /// The initial owner, capability, revision, epoch or actual report source retired.
    RetiredSource,
    /// No explicit current readback observation has been requested.
    NotRequested,
    /// No actual empty output drain boundary and current notice observation yet.
    AwaitingEmptyBoundary,
    /// A real report was accepted but not followed by a current notice pass yet.
    AwaitingNotice,
    /// No exact current binding or no current report for the target.
    ChangedBinding,
    /// The ledger lacks this source's latest exact accepted Reported value.
    NoCurrentReport,
}

/// The latest exact finite report accepted from the actual live host.
/// This carries neither producer frame/time nor a delivery receipt.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CurrentPluginReadback {
    pub(super) target: ParameterTargetId,
    pub(super) value: f64,
    pub(super) revision: ProjectRevision,
    pub(super) graph_generation: u64,
    pub(super) capability_generation: CapabilityGeneration,
}

impl CurrentPluginReadback {
    /// Stable semantic parameter.
    #[must_use]
    pub const fn target(&self) -> ParameterTargetId {
        self.target
    }
    /// Actual reported normalized value (not a host-resolved reference).
    #[must_use]
    pub const fn value(&self) -> f64 {
        self.value
    }
    /// Current Project revision observed at qualification.
    #[must_use]
    pub const fn revision(&self) -> ProjectRevision {
        self.revision
    }
    /// Current active routing surface generation.
    #[must_use]
    pub const fn graph_generation(&self) -> u64 {
        self.graph_generation
    }
    /// Initial current host publication; later generations are not certified.
    #[must_use]
    pub const fn capability_generation(&self) -> CapabilityGeneration {
        self.capability_generation
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Phase {
    Unsupported,
    Dormant,
    EmptyRequired,
    InitialNoticeRequired,
    Ready,
    Retired,
}

pub(super) struct ReadbackOwner {
    revision: ProjectRevision,
    capability: Option<CapabilityGeneration>,
    epoch: Option<ClockEpochId>,
    phase: Phase,
    pending: BTreeMap<ParameterTargetId, ParamValueObservation>,
    confirmed: BTreeMap<ParameterTargetId, ParamValueObservation>,
}

impl ReadbackOwner {
    pub(super) fn new(
        revision: ProjectRevision,
        publication: Option<&ParameterEnumerationStatus>,
        fresh_connection: bool,
    ) -> Self {
        let capability = if fresh_connection {
            initial_generation(publication)
        } else {
            None
        };
        Self {
            revision,
            capability,
            epoch: None,
            phase: if capability.is_some() {
                Phase::Dormant
            } else {
                Phase::Unsupported
            },
            pending: BTreeMap::new(),
            confirmed: BTreeMap::new(),
        }
    }

    pub(super) fn retired(&self) -> bool {
        self.phase == Phase::Retired
    }

    pub(super) fn monitoring(&self) -> bool {
        matches!(
            self.phase,
            Phase::EmptyRequired | Phase::InitialNoticeRequired | Phase::Ready
        )
    }

    pub(super) fn request(
        &mut self,
        revision: ProjectRevision,
        epoch: ClockEpochId,
        publication: Option<&ParameterEnumerationStatus>,
        fresh: bool,
    ) -> Result<(), PluginReadbackBlock> {
        if self.phase == Phase::Unsupported {
            return Err(PluginReadbackBlock::UnsupportedInitialPublication);
        }
        if !self.current(revision, epoch, publication, fresh) {
            return Err(PluginReadbackBlock::RetiredSource);
        }
        if self.phase == Phase::Dormant {
            self.phase = Phase::EmptyRequired;
        }
        Ok(())
    }

    pub(super) fn retire(&mut self) {
        if self.phase != Phase::Unsupported {
            self.phase = Phase::Retired;
        }
        self.pending.clear();
        self.confirmed.clear();
    }

    /// Check the exact host/handle at the actual drain seam and the current
    /// registry publication without scanning. Once retired, this initial
    /// handle is never re-armed by a different capability or revision.
    pub(super) fn current(
        &mut self,
        revision: ProjectRevision,
        epoch: ClockEpochId,
        publication: Option<&ParameterEnumerationStatus>,
        source_matches: bool,
    ) -> bool {
        if matches!(self.phase, Phase::Unsupported | Phase::Retired) {
            return false;
        }
        if !source_matches
            || self.revision != revision
            || initial_generation(publication) != self.capability
            || self.epoch.is_some_and(|old| old != epoch)
        {
            self.retire();
            return false;
        }
        true
    }

    pub(super) fn empty_output(&mut self, epoch: ClockEpochId) {
        if self.phase == Phase::EmptyRequired {
            self.epoch = Some(epoch);
            self.phase = Phase::InitialNoticeRequired;
        }
    }

    pub(super) fn accepted(
        &mut self,
        target: ParameterTargetId,
        observation: ParamValueObservation,
    ) {
        if self.phase != Phase::Ready {
            return;
        }
        // The old confirmed report is not current while a new one awaits
        // the post-report actual notice check.
        self.clear_target(target);
        if self.pending.len() + self.confirmed.len() >= MAX_REPORTED_TARGETS {
            self.retire();
            return;
        }
        self.pending.insert(target, observation);
    }

    pub(super) fn clear_target(&mut self, target: ParameterTargetId) {
        self.pending.remove(&target);
        self.confirmed.remove(&target);
    }

    /// A fresh actual notice pass, after the initial empty drain or an
    /// accepted report and with unchanged publication, confirms only
    /// the marker's current authority (not when it was produced).
    pub(super) fn notices_current(&mut self) {
        match self.phase {
            Phase::InitialNoticeRequired => self.phase = Phase::Ready,
            Phase::Ready => self.confirmed.append(&mut self.pending),
            _ => {}
        }
    }

    pub(super) fn observation(
        &mut self,
        target: ParameterTargetId,
        latest: Option<ParamValueObservation>,
        graph_generation: u64,
    ) -> Result<CurrentPluginReadback, PluginReadbackBlock> {
        match self.phase {
            Phase::Unsupported => return Err(PluginReadbackBlock::UnsupportedInitialPublication),
            Phase::Retired => return Err(PluginReadbackBlock::RetiredSource),
            Phase::Dormant => return Err(PluginReadbackBlock::NotRequested),
            Phase::EmptyRequired | Phase::InitialNoticeRequired => {
                return Err(PluginReadbackBlock::AwaitingEmptyBoundary);
            }
            Phase::Ready => {}
        }
        if self.pending.contains_key(&target) {
            return Err(PluginReadbackBlock::AwaitingNotice);
        }
        let Some(confirmed) = self.confirmed.get(&target).copied() else {
            return Err(PluginReadbackBlock::NoCurrentReport);
        };
        if latest != Some(confirmed) {
            self.clear_target(target);
            return Err(PluginReadbackBlock::NoCurrentReport);
        }
        let value = confirmed
            .value
            .ok_or(PluginReadbackBlock::NoCurrentReport)?
            .get();
        let capability = self
            .capability
            .ok_or(PluginReadbackBlock::UnsupportedInitialPublication)?;
        Ok(CurrentPluginReadback {
            target,
            value,
            revision: self.revision,
            graph_generation,
            capability_generation: capability,
        })
    }
}

fn initial_generation(status: Option<&ParameterEnumerationStatus>) -> Option<CapabilityGeneration> {
    let ParameterEnumerationStatus::Current(snapshot) = status? else {
        return None;
    };
    let generation = snapshot.generation();
    // Pinned RF tracker guarantees first successful publication is 1,
    // structural invalidation/republication advances it even if IDs stay.
    (generation.get() == 1).then_some(generation)
}
