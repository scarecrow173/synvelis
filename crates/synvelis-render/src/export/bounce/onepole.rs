//! Production first-party processor registry for detached frame-zero bounces.
//! No ABI discovery, live-state capture or master-render evidence is accepted.
use super::super::RunStop;
use super::{BounceRequest, capability};
use crate::{
    PersistedPluginStateProjection,
    processor::onepole_preset::{FreshOnePole, OnePoleFrameZero},
};
use ruviform_audio_core::{ChannelLayout, SampleFormat};
use std::collections::BTreeMap;
use synvelis_player::{
    ProcessorConnectError, ProcessorConnectRequest, ProcessorConnection, ProcessorHost,
    host::ProcessorLease,
};
use synvelis_project::plugin_state::{
    CaptureMode, CaptureObservation, PluginStateBinding, PluginStateCapture,
    PluginStateCaptureError, PluginStateExternalDependencyEvidence, PluginStateFailureKind,
    PluginStatePort, PluginStateReceipt, PluginStateRestorePlanAction, PluginStateRestoreRequest,
    PluginStateSaveRequest, PluginStateSession, PluginStateStore,
    SelectedCorrelatedPluginStateManifest, StateCaptureQuality, StateQualityPolicy,
    select_correlated_plugin_state_manifest,
};
use synvelis_project::{
    BuildMode, PortDirection, PortRole, ProcessorBinding, ProcessorId, Project, ProjectController,
    ProjectRevision,
};

const CAPACITY: usize = 64;

pub(super) struct Host {
    slots: BTreeMap<ProcessorId, Option<FreshOnePole>>,
    rate: u32,
    channels: u8,
}

impl Host {
    fn new(project: &Project, rate: u32) -> Result<Self, &'static str> {
        let channels = project
            .routing
            .port_channel_count()
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| matches!(n, 1 | 2))
            .ok_or("unsupported OnePole routing layout")?;
        let processors = &project.routing.processors;
        if rate == 0 || processors.is_empty() || processors.len() > CAPACITY {
            return Err("invalid OnePole bank geometry or processor count");
        }
        let registered = ProcessorBinding::Resolved(OnePoleFrameZero::plugin_ref());
        let mut slots = BTreeMap::new();
        for (&id, p) in processors {
            if p.id != id || p.binding != registered {
                return Err("unregistered processor in frame-zero bounce");
            }
            slots.insert(id, None);
        }
        Ok(Self {
            slots,
            rate,
            channels,
        })
    }

    fn bind_preset(
        &mut self,
        id: ProcessorId,
        preset: OnePoleFrameZero,
    ) -> Result<(), &'static str> {
        if preset.geometry() != (self.rate, self.channels) {
            return Err("OnePole preset rate/layout mismatch");
        }
        let slot = self
            .slots
            .get_mut(&id)
            .filter(|v| v.is_none())
            .ok_or("duplicate or unknown OnePole binding")?;
        *slot = Some(preset.instantiate());
        Ok(())
    }
}

impl PluginStatePort for Host {
    fn describe(&self, id: ProcessorId) -> Option<PluginStateBinding> {
        self.slots.get(&id)?;
        let d = OnePoleFrameZero::plugin_ref();
        Some(PluginStateBinding {
            descriptor: d.descriptor,
            version: d.version,
            capability_revision: d.capability_revision,
            host_runtime_instance: "synvelis/frame-zero-onepole".into(),
            graph_generation: 0,
        })
    }

    fn restore(&mut self, id: ProcessorId, bytes: &[u8]) -> Result<(), PluginStateCaptureError> {
        let preset = OnePoleFrameZero::decode(bytes)
            .map_err(|_| PluginStateCaptureError::Failed(PluginStateFailureKind::Corrupt))?;
        self.bind_preset(id, preset)
            .map_err(|_| PluginStateCaptureError::Failed(PluginStateFailureKind::Unavailable))
    }

    fn capture(
        &mut self,
        id: ProcessorId,
        _: CaptureMode,
    ) -> Result<PluginStateCapture, PluginStateCaptureError> {
        let fresh =
            self.slots
                .get(&id)
                .and_then(Option::as_ref)
                .ok_or(PluginStateCaptureError::Failed(
                    PluginStateFailureKind::Unavailable,
                ))?;
        let blob = fresh
            .settings()
            .map_err(|_| PluginStateCaptureError::Failed(PluginStateFailureKind::Corrupt))?
            .encode();
        Ok(PluginStateCapture {
            blob,
            achieved: StateCaptureQuality::Quiescent,
            observation: CaptureObservation {
                processing: false,
                stable_boundary: true,
            },
            external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
            detail: None,
        })
    }
}

impl ProcessorHost for Host {
    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        let layout = if self.channels == 1 {
            ChannelLayout::Mono
        } else {
            ChannelLayout::Stereo
        };
        if request.mode != BuildMode::Offline
            || request.processor.binding
                != ProcessorBinding::Resolved(OnePoleFrameZero::plugin_ref())
            || request.port_format.sample_rate.get() != self.rate
            || request.port_format.sample_format != SampleFormat::F32
            || request.port_format.layout != layout
            || request.ports.len() != 2
            || ![PortDirection::Input, PortDirection::Output]
                .iter()
                .all(|&dir| {
                    request.ports.iter().any(|p| {
                        p.role == PortRole::Main
                            && p.direction == dir
                            && p.channels == u32::from(self.channels)
                    })
                })
        {
            return Err(ProcessorConnectError::Incompatible);
        }
        let fresh = self
            .slots
            .get_mut(&request.processor.id)
            .and_then(Option::take)
            .ok_or(ProcessorConnectError::Unavailable)?;
        Ok(ProcessorConnection {
            processor: Box::new(fresh.into_dsp()),
            lease: ProcessorLease::new(|| {}),
            control: None,
            state_handle: None,
        })
    }
}

/// Save exactly the supplied first-party frame-zero presets in the existing
/// plugin-state store, pinned to the current saved head. No project edit or live
/// plugin instance is touched. Refuses a partial bank or another plugin family.
///
/// # Errors
/// Fails before publication on stale revision, unsupported registry/geometry,
/// missing coverage, or failed Strict capture. Store failures propagate.
pub fn save_onepole_presets<S: PluginStateStore>(
    controller: &ProjectController,
    store: S,
    rate: u32,
    presets: &BTreeMap<ProcessorId, OnePoleFrameZero>,
    stored_at: String,
) -> Result<PluginStateReceipt, String> {
    let saved = controller
        .saved()
        .filter(|s| s.revision == controller.live_revision())
        .ok_or("save the current project before its OnePole presets")?;
    let project = controller.live();
    let mut host = Host::new(project, rate)?;
    if presets.len() != host.slots.len() {
        return Err("incomplete OnePole preset coverage".into());
    }
    for (&id, &preset) in presets {
        host.bind_preset(id, preset)?;
    }
    PluginStateSession::new(host, store)
        .save(&PluginStateSaveRequest {
            project,
            project_revision: saved.revision.0,
            project_head: Some(saved.head.clone()),
            mode: CaptureMode::Quiescent,
            policy: StateQualityPolicy::Strict,
            stored_at,
        })
        .map_err(|e| e.to_string())
}

fn select(
    store: &dyn PluginStateStore,
    project: &Project,
    revision: ProjectRevision,
    head: &str,
) -> Result<SelectedCorrelatedPluginStateManifest, String> {
    let names = store.manifest_names().map_err(|e| e.to_string())?;
    let candidates = names
        .into_iter()
        .map(|name| {
            let bytes = store.read_manifest(&name)?;
            Ok((name, bytes))
        })
        .collect::<Result<Vec<_>, synvelis_project::plugin_state::PluginStateStoreError>>()
        .map_err(|e| e.to_string())?;
    select_correlated_plugin_state_manifest(&candidates, project.project_id, revision.0, Some(head))
        .map_err(|e| e.to_string())
}

/// Recheck the selected immutable state and its blobs without constructing an
/// engine. A newer distinct selection for the same saved head invalidates a preview.
///
/// # Errors
/// Returns the state-store or correlation error, or refuses a changed selection.
pub fn verify_onepole_selection(
    store: &dyn PluginStateStore,
    project: &Project,
    revision: ProjectRevision,
    head: &str,
    name: &str,
) -> Result<(), String> {
    let selected = select(store, project, revision, head)?;
    if selected.name != name {
        return Err("frame-zero state selection changed".into());
    }
    PersistedPluginStateProjection::from_store_manifest(store, name).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn restore<S: PluginStateStore>(
    controller: &ProjectController,
    store: S,
    request: BounceRequest,
) -> Result<(Host, PersistedPluginStateProjection), RunStop> {
    let project = controller.live();
    let saved = controller
        .saved()
        .filter(|s| s.revision == request.revision && controller.live_revision() == s.revision)
        .ok_or_else(|| capability("frame-zero restore requires this saved project revision"))?;
    let selected = select(&store, project, saved.revision, &saved.head).map_err(capability)?;
    let evidence = PersistedPluginStateProjection::from_store_manifest(&store, &selected.name)
        .map_err(|e| capability(e.to_string()))?;
    if evidence.manifest_digest() != synvelis_project::ContentDigest::sha256(&selected.bytes) {
        return Err(capability("selected manifest changed"));
    }
    let mut state = PluginStateSession::new(
        Host::new(project, request.sample_rate).map_err(capability)?,
        store,
    );
    let plan = state
        .prepare_restore_with_policy(
            &PluginStateRestoreRequest {
                manifest: Some(selected.name.clone()),
                project,
            },
            StateQualityPolicy::Strict,
        )
        .map_err(|e| capability(e.to_string()))?;
    if !plan.missing_states.is_empty()
        || plan.manifest_digest != evidence.manifest_digest()
        || plan.records.len() != project.routing.processors.len()
    {
        return Err(capability("incomplete frame-zero restore plan"));
    }
    let (mut host, _) = state.into_parts();
    for record in plan.records {
        let PluginStateRestorePlanAction::Apply { bytes } = record.action else {
            return Err(capability("frame-zero state was not admitted"));
        };
        if record.external_dependencies != PluginStateExternalDependencyEvidence::SelfContained {
            return Err(capability(
                "OnePole frame-zero preset must be self-contained",
            ));
        }
        host.restore(record.processor_id, &bytes)
            .map_err(|e| capability(format!("OnePole restore: {e:?}")))?;
        let restored = host
            .capture(record.processor_id, CaptureMode::Quiescent)
            .map_err(|e| capability(format!("OnePole readback: {e:?}")))?;
        if restored.blob != bytes {
            return Err(capability(
                "OnePole exact restored state readback differs from strict blob",
            ));
        }
    }
    Ok((host, evidence))
}
