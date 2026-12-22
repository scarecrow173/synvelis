//! Process-local attestation of a contiguous physical process range, independent
//! of event accuracy, consent and the realtime callback size.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ruviform_plugin_core::{
    FrameRingCallObservation, FrameRingOutputObservation, OwnedPluginDescriptor,
    PluginArtifactIdentity, PluginDescriptor, PluginHostMode, PluginProvenance, ProcessConfig,
    ProvenanceAuthority, ProvenanceField,
};
use ruviform_plugin_host::{
    EndpointAttachOptions, EndpointBounds, EndpointDetachStatus, EndpointDetachToken,
    EndpointDetachUnobservability, HostCommand, HostReply, OutOfProcessIsolation, OutOfProcessSpec,
    PluginEndpoint, PluginHandle, PluginHost,
};
use sha2::{Digest, Sha256};
use synvelis_project::{BuildMode, PluginRef, ProcessorBinding, ProcessorId};

use super::{ProcessorConnectError, ProcessorConnectRequest, ProcessorLease};

const REFUSED: ProcessorConnectError = ProcessorConnectError::CapabilityUnsupported;

fn host_observed<T>(field: &ProvenanceField<T>) -> Option<&T> {
    match field {
        ProvenanceField::Value {
            value,
            authority: ProvenanceAuthority::HostObserved,
        } => Some(value),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LoadedBuild {
    descriptor: OwnedPluginDescriptor,
    artifact: String,
    abi: String,
    adapter: String,
}

impl LoadedBuild {
    fn read(p: &PluginProvenance) -> Option<Self> {
        let ProvenanceField::Value {
            value: descriptor,
            authority: ProvenanceAuthority::ScanVerified | ProvenanceAuthority::HostObserved,
        } = &p.descriptor
        else {
            return None;
        };
        let PluginArtifactIdentity::BinarySha256(artifact) = host_observed(&p.artifact)? else {
            return None;
        };
        let abi = host_observed(&p.abi)?;
        let adapter = host_observed(&p.adapter_revision)?;
        if !matches!(
            host_observed(&p.host_mode),
            Some(PluginHostMode::OutOfProcess)
        ) || !matches!(abi.as_str(), "vst3" | "clap")
            || adapter.is_empty()
            || descriptor.id.is_empty()
            || descriptor.version.is_empty()
            || artifact.len() != 64
            || !artifact.bytes().all(|b| b.is_ascii_hexdigit())
            || host_observed(&p.instance)?.token.is_empty()
        {
            return None;
        }
        Some(Self {
            descriptor: descriptor.clone(),
            artifact: artifact.clone(),
            abi: abi.clone(),
            adapter: adapter.clone(),
        })
    }
}

fn runner_digest(path: &Path) -> Result<[u8; 32], ProcessorConnectError> {
    // Never resolve an unqualified executable through PATH in a qualified route.
    if !path.is_absolute() {
        return Err(REFUSED);
    }
    let mut source = std::fs::File::open(path).map_err(|_| REFUSED)?;
    let mut digest = Sha256::new();
    std::io::copy(&mut source, &mut digest).map_err(|_| REFUSED)?;
    Ok(digest.finalize().into())
}

/// One non-forgeable-by-construction observation read directly from the SDK
/// endpoint. Keeping the detach token prevents pooling traces across instances.
pub struct ProcessRangeObservation {
    token: EndpointDetachToken,
    call: FrameRingCallObservation,
}

impl ProcessRangeObservation {
    /// Captures the latest diagnostics observation; caller must first enable
    /// diagnostics on a frame-indexed L1 endpoint. Non-RT qualification only.
    ///
    /// # Errors
    /// Rejects a missing physical call, diagnostics or endpoint token.
    pub fn capture(endpoint: &PluginEndpoint) -> Result<Self, ProcessorConnectError> {
        Ok(Self {
            token: endpoint.detach_token().ok_or(REFUSED)?,
            call: endpoint.frame_ring_observation().ok_or(REFUSED)?,
        })
    }
}

fn sweep_valid(
    config: ProcessConfig,
    calls: impl IntoIterator<Item = FrameRingCallObservation>,
) -> bool {
    let max = config.max_frames();
    let min = config.min_frames();
    if min == 0 || min > max {
        return false;
    }
    let latency = 2 * u64::from(max);
    let shapes = [max, max].into_iter().chain(min..=max).chain([max, max]);
    let mut received = calls.into_iter();
    let mut cursor = 0_u64;
    let mut output = 0_u64;
    let mut generation = None;
    for (index, n) in shapes.enumerate() {
        let Some(r) = received.next() else {
            return false;
        };
        let Some(end) = cursor.checked_add(u64::from(n)) else {
            return false;
        };
        if *generation.get_or_insert(r.activation_generation) != r.activation_generation
            || usize::try_from(r.physical_block_index) != Ok(index)
            || r.fixed_latency_frames != latency
            || r.stream_cursor_before != cursor
            || r.stream_cursor_after != end
            || r.production_input_start != cursor
            || r.production_input_frames != n
            || r.submit_drops_total != 0
            || r.invalidations_total != 0
        {
            return false;
        }
        if cursor < latency {
            if r.coverage.warmup_frames != n || r.coverage.classified_frames() != n {
                return false;
            }
        } else {
            if r.output != FrameRingOutputObservation::Validated
                || r.coverage.validated_frames != n
                || r.coverage.classified_frames() != n
                || r.output_source_start != output
                || r.output_source_frames != n
            {
                return false;
            }
            output += u64::from(n);
        }
        cursor = end;
    }
    // The two flush callbacks are exactly the fixed latency. Every submitted
    // frame from the qualified sweep has now been observed at its output turn.
    received.next().is_none() && output == cursor - latency
}

/// Non-persistable evidence for one build, native OS/architecture, real L1
/// backend, rate, callback and authoring capability revision. This does not
/// certify timing precision, grant degraded consent or authorize an offline render.
#[derive(Clone, Debug)]
pub struct CertifiedProcessRange {
    build: LoadedBuild,
    config: ProcessConfig,
    callback_frames: u32,
    capability_revision: u64,
    runner: [u8; 32],
}

impl CertifiedProcessRange {
    /// Runs a non-RT qualification against a fresh, explicitly selected L1
    /// binary and activation. The callback stimulates the real endpoint,
    /// checks its independent PCM oracle and returns captured observations.
    /// The callback cannot replace the host's runner or activation geometry.
    /// This first contract covers stereo f32, default bundled L1 with two
    /// lookahead blocks and the frame-indexed PCM contract only.
    ///
    /// # Errors
    /// Fails on a lifecycle, identity, runner, observation or cleanup error;
    /// no certificate is issued from a partial or substituted sweep.
    pub fn qualify(
        runner: &Path,
        descriptor: PluginDescriptor,
        config: ProcessConfig,
        callback_frames: u32,
        capability_revision: u64,
        measure: impl FnOnce(
            &mut PluginEndpoint,
            &PluginHost,
            PluginHandle,
            &PluginProvenance,
        ) -> Result<Vec<ProcessRangeObservation>, ProcessorConnectError>,
    ) -> Result<Self, ProcessorConnectError> {
        if config.min_frames() == 0
            || !(config.min_frames()..=config.max_frames()).contains(&callback_frames)
        {
            return Err(REFUSED);
        }
        let runner_before = runner_digest(runner)?;
        let mut host = PluginHost::new();
        host.register_out_of_process(OutOfProcessSpec::new(
            descriptor,
            runner.as_os_str().to_owned(),
        ))
        .map_err(|_| REFUSED)?;
        let HostReply::Instantiated { handle } = host
            .execute(HostCommand::Instantiate {
                plugin_id: descriptor.id.to_owned(),
            })
            .map_err(|_| REFUSED)?
        else {
            return Err(REFUSED);
        };
        let execute = |host: &mut PluginHost, command| match host.execute(command) {
            Ok(HostReply::Ok) => Ok(()),
            _ => Err(REFUSED),
        };
        let result = (|| {
            execute(&mut host, HostCommand::Initialize { handle })?;
            execute(&mut host, HostCommand::Activate { handle, config })?;
            let HostReply::Provenance { provenance } = host
                .execute(HostCommand::QueryProvenance { handle })
                .map_err(|_| REFUSED)?
            else {
                return Err(REFUSED);
            };
            let measured_build = LoadedBuild::read(&provenance).ok_or(REFUSED)?;
            if !measured_build.descriptor.matches(&descriptor) {
                return Err(REFUSED);
            }
            execute(&mut host, HostCommand::StartProcessing { handle })?;
            let mut ep = host
                .prepare_endpoint_with_options(
                    handle,
                    EndpointBounds {
                        max_frames: config.max_frames(),
                        channels: 2,
                    },
                    EndpointAttachOptions::frame_indexed_pcm_v1(),
                )
                .map_err(|_| REFUSED)?;
            ep.frame_ring_diagnostics_control()
                .ok_or(REFUSED)?
                .set_enabled(true);
            let proof = measure(&mut ep, &host, handle, &provenance)?;
            let cert = Self::from_observations(
                (&mut host, handle),
                runner,
                config,
                callback_frames,
                capability_revision,
                proof,
            )?;
            if cert.build != measured_build || cert.runner != runner_before {
                return Err(REFUSED);
            }
            Ok(cert)
        })();
        let stopped = execute(&mut host, HostCommand::StopProcessing { handle });
        let deactivated = execute(&mut host, HostCommand::Deactivate { handle });
        let destroyed = execute(&mut host, HostCommand::Destroy { handle });
        let cert = result?;
        stopped?;
        deactivated?;
        destroyed?;
        Ok(cert)
    }

    /// Binds a real endpoint trace to the still-live host instance. Submit two
    /// maximum-sized warmup calls, each integer in min..=max exactly once, and
    /// two maximum-sized flush calls. Every measured input frame must reappear
    /// in a validated output span after the fixed L1 latency. Callers check
    /// their independent PCM oracle separately; range evidence grants no event
    /// precision. Scoped to the native OS/architecture running this probe.
    ///
    /// # Errors
    /// Rejects incomplete or mixed traces, wrong instance, non-observed output,
    /// missing ABI/build provenance or an unreadable runner. Non-RT only.
    fn from_observations(
        live: (&mut PluginHost, PluginHandle),
        runner: &Path,
        config: ProcessConfig,
        callback_frames: u32,
        capability_revision: u64,
        observations: impl IntoIterator<Item = ProcessRangeObservation>,
    ) -> Result<Self, ProcessorConnectError> {
        let (host, handle) = live;
        let mut trace = observations.into_iter().peekable();
        let token = trace.peek().ok_or(REFUSED)?.token;
        let mut mixed = false;
        if token.slot() != handle.slot()
            || token.instance_generation() != handle.generation()
            || host.endpoint_detach_receipt(token).status
                != EndpointDetachStatus::Unobserved(EndpointDetachUnobservability::ReturnPending)
            || !(config.min_frames()..=config.max_frames()).contains(&callback_frames)
            || !sweep_valid(
                config,
                trace.map(|x| {
                    mixed |= x.token != token;
                    x.call
                }),
            )
            || mixed
        {
            return Err(REFUSED);
        }
        let HostReply::Provenance { provenance } = host
            .execute(HostCommand::QueryProvenance { handle })
            .map_err(|_| REFUSED)?
        else {
            return Err(REFUSED);
        };
        Ok(Self {
            build: LoadedBuild::read(&provenance).ok_or(REFUSED)?,
            runner: runner_digest(runner)?,
            config,
            callback_frames,
            capability_revision,
        })
    }

    fn request(
        &self,
        request: &ProcessorConnectRequest,
    ) -> Result<ProcessConfig, ProcessorConnectError> {
        let ProcessorBinding::Resolved(plugin) = &request.processor.binding else {
            return Err(REFUSED);
        };
        if self.matches_binding(plugin)
            && request.mode == BuildMode::Realtime
            && request.port_format.layout == ruviform_audio_core::ChannelLayout::Stereo
            && request.port_format.sample_format == ruviform_audio_core::SampleFormat::F32
            && self.config.sample_rate() == request.port_format.sample_rate
            && self.callback_frames == request.max_frames
        {
            Ok(self.config)
        } else {
            Err(REFUSED)
        }
    }

    fn matches_binding(&self, plugin: &PluginRef) -> bool {
        // PluginRef::version is a project-declared registry tag, not an ABI
        // descriptor version. The actual descriptor (including version) is
        // checked on the instance at attach and again before reactivation.
        plugin.descriptor == self.build.descriptor.id
            && plugin.capability_revision == self.capability_revision
    }

    fn current_token(
        &self,
        host: &mut PluginHost,
        handle: PluginHandle,
        runner: &Path,
    ) -> Result<String, ProcessorConnectError> {
        if runner_digest(runner)? != self.runner {
            return Err(REFUSED);
        }
        let HostReply::Provenance { provenance } = host
            .execute(HostCommand::QueryProvenance { handle })
            .map_err(|_| REFUSED)?
        else {
            return Err(REFUSED);
        };
        if LoadedBuild::read(&provenance).as_ref() != Some(&self.build) {
            return Err(REFUSED);
        }
        Ok(host_observed(&provenance.instance)
            .ok_or(REFUSED)?
            .token
            .clone())
    }
}

#[derive(Default)]
struct Entries {
    registered: BTreeMap<ProcessorId, CertifiedProcessRange>,
    attached: BTreeMap<(u64, ProcessorId), Binding>,
}

#[derive(Clone)]
struct Binding {
    handle: PluginHandle,
    token: String,
    plugin: PluginRef,
    runner: PathBuf,
}

/// Read-only view for state restoration on the same registered host. Clones
/// share the live generation bindings; dropping the owning lease retires one
/// binding without disturbing another processor or generation.
#[derive(Clone, Default)]
pub struct CertifiedRangeActivations(Rc<RefCell<Entries>>);

impl CertifiedRangeActivations {
    pub(super) fn register(&self, processor: ProcessorId, range: CertifiedProcessRange) {
        let mut entries = self.0.borrow_mut();
        entries.attached.retain(|&(_, id), _| id != processor);
        entries.registered.insert(processor, range);
    }

    pub(super) fn resolve(
        &self,
        request: &ProcessorConnectRequest,
    ) -> Result<ProcessConfig, ProcessorConnectError> {
        if let Some(range) = self.0.borrow().registered.get(&request.processor.id) {
            return range.request(request);
        }
        if request.max_frames == 0 {
            return Err(ProcessorConnectError::Invalid);
        }
        ProcessConfig::new(request.port_format.sample_rate, 1, request.max_frames)
            .map_err(|_| ProcessorConnectError::Invalid)
    }

    pub(super) fn bind(
        &self,
        request: &ProcessorConnectRequest,
        host: &mut PluginHost,
        handle: PluginHandle,
        runner: Option<&PathBuf>,
    ) -> Result<Option<ProcessorLease>, ProcessorConnectError> {
        let key = (request.generation, request.processor.id);
        let mut entries = self.0.borrow_mut();
        let Some(range) = entries.registered.get(&request.processor.id) else {
            return Ok(None);
        };
        let ProcessorBinding::Resolved(plugin) = &request.processor.binding else {
            return Err(REFUSED);
        };
        let runner = runner.ok_or(REFUSED)?;
        let token = range.current_token(host, handle, runner)?;
        if entries.attached.contains_key(&key) {
            return Err(REFUSED);
        }
        entries.attached.insert(
            key,
            Binding {
                handle,
                token,
                plugin: plugin.clone(),
                runner: runner.clone(),
            },
        );
        let registry = self.clone();
        Ok(Some(ProcessorLease::new(move || {
            registry.retire(key.0, key.1, handle);
        })))
    }

    fn retire(&self, generation: u64, id: ProcessorId, handle: PluginHandle) {
        let mut entries = self.0.borrow_mut();
        let key = (generation, id);
        if entries
            .attached
            .get(&key)
            .is_some_and(|b| b.handle == handle)
        {
            entries.attached.remove(&key);
        }
    }

    /// Returns the original activation geometry only for the current matching
    /// handle, build and project binding. Unregistered processors return
    /// `Ok(None)` and keep their legacy geometry.
    ///
    /// # Errors
    /// A registered processor without a matching live lease or whose identity
    /// has changed is refused; it never silently falls back to the default.
    pub fn recheck(
        &self,
        generation: u64,
        processor: ProcessorId,
        handle: PluginHandle,
        plugin: Option<&PluginRef>,
        host: &mut PluginHost,
    ) -> Result<Option<ProcessConfig>, ProcessorConnectError> {
        let entries = self.0.borrow();
        let Some(range) = entries.registered.get(&processor) else {
            return Ok(None);
        };
        let b = entries
            .attached
            .get(&(generation, processor))
            .ok_or(REFUSED)?;
        if b.handle != handle
            || plugin != Some(&b.plugin)
            || range.current_token(host, handle, &b.runner)? != b.token
        {
            return Err(REFUSED);
        }
        Ok(Some(range.config))
    }
}

pub(super) fn qualified_runner(spec: &OutOfProcessSpec) -> Option<PathBuf> {
    (spec.args.is_empty()
        && spec.lookahead_blocks == 2
        && spec.isolation == OutOfProcessIsolation::Bundled)
        .then(|| PathBuf::from(&spec.program))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_audio_core::SampleRate;
    use ruviform_plugin_core::PluginInstanceIdentity;

    fn provenance() -> PluginProvenance {
        PluginProvenance {
            descriptor: ProvenanceField::scan_verified(OwnedPluginDescriptor {
                id: "native.test".into(),
                version: "1.2".into(),
                ..OwnedPluginDescriptor::default()
            }),
            artifact: ProvenanceField::host_observed(PluginArtifactIdentity::BinarySha256(
                "aa".repeat(32),
            )),
            abi: ProvenanceField::host_observed("clap".into()),
            host_mode: ProvenanceField::host_observed(PluginHostMode::OutOfProcess),
            adapter_revision: ProvenanceField::host_observed("1".into()),
            instance: ProvenanceField::host_observed(PluginInstanceIdentity {
                token: "instance-test".into(),
            }),
        }
    }

    #[test]
    fn validates_all_inputs_at_their_later_output_turn_without_mixing_activations() {
        let cfg = ProcessConfig::new(SampleRate::new(48_000).unwrap(), 2, 4).unwrap();
        let mut rows = Vec::new();
        let mut at = 0;
        for (i, n) in [4, 4, 2, 3, 4, 4, 4].into_iter().enumerate() {
            let mut r = FrameRingCallObservation::default();
            r.physical_block_index = u64::try_from(i).unwrap();
            r.fixed_latency_frames = 8;
            r.production_input_start = at;
            r.stream_cursor_before = at;
            at += u64::from(n);
            r.stream_cursor_after = at;
            r.production_input_frames = n;
            if i < 2 {
                r.coverage.warmup_frames = n;
            } else {
                r.output_source_start = r.stream_cursor_before - 8;
                r.output_source_frames = n;
                r.output = FrameRingOutputObservation::Validated;
                r.coverage.validated_frames = n;
            }
            rows.push(r);
        }
        assert!(sweep_valid(cfg, rows.iter().copied()));
        assert!(!sweep_valid(cfg, rows[..6].iter().copied()));
        let mut wrong = rows.clone();
        wrong[3].production_input_frames = 2;
        assert!(!sweep_valid(cfg, wrong));
        let mut wrong = rows.clone();
        wrong[4].activation_generation = 1;
        assert!(!sweep_valid(cfg, wrong));
        rows[5].coverage.validated_frames -= 1;
        rows[5].coverage.provisional_frames = 1;
        assert!(!sweep_valid(cfg, rows));
    }

    #[test]
    fn requires_each_integer_in_the_same_range_and_corroborated_load_identity() {
        let cfg = ProcessConfig::new(SampleRate::new(48_000).unwrap(), 128, 512).unwrap();
        assert!(!sweep_valid(cfg, []));
        assert!(!sweep_valid(cfg, [FrameRingCallObservation::default()]));
        let p = provenance();
        assert!(LoadedBuild::read(&p).is_some());
        let mut altered = provenance();
        altered.abi = ProvenanceField::plugin_reported("clap".into());
        assert!(LoadedBuild::read(&altered).is_none());
        let mut missing = provenance();
        missing.artifact = ProvenanceField::Unknown;
        assert!(LoadedBuild::read(&missing).is_none());
        let mut misplaced = provenance();
        misplaced.host_mode = ProvenanceField::host_observed(PluginHostMode::InProcess);
        assert!(LoadedBuild::read(&misplaced).is_none());
    }
}
