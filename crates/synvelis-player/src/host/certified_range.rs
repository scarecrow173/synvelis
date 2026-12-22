//! Process-local attestation of a contiguous physical process range, independent
//! of event accuracy, consent and the realtime callback size.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ruviform_plugin_core::{
    OwnedPluginDescriptor, PluginArtifactIdentity, PluginHostMode, PluginProvenance, ProcessConfig,
    ProvenanceAuthority, ProvenanceField,
};
use ruviform_plugin_host::{
    HostCommand, HostReply, OutOfProcessIsolation, OutOfProcessSpec, PluginHandle, PluginHost,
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
    /// Records a trusted measurement supplier's complete, ordered physical sizes
    /// under one activation of the given build on this OS/architecture. The
    /// supplier must pass only sizes actually processed and observed by the
    /// child, not requested sizes or substituted output. The supported backend
    /// is the unmodified L1 route (bundled, lookahead 2, no custom argv).
    /// A scan/descriptor alone, endpoints of a range, and a single block
    /// measurement cannot certify an unobserved integer inside the interval.
    ///
    /// # Errors
    /// Rejects incomplete coverage, unverifiable identity, invalid geometry,
    /// or an unreadable runner. Non-RT only; hashes the runner's binary.
    pub fn from_observations(
        provenance: &PluginProvenance,
        runner: &Path,
        config: ProcessConfig,
        callback_frames: u32,
        capability_revision: u64,
        observed_lengths: impl IntoIterator<Item = u32>,
    ) -> Result<Self, ProcessorConnectError> {
        if config.min_frames() == 0
            || !(config.min_frames()..=config.max_frames()).contains(&callback_frames)
            || !observed_lengths
                .into_iter()
                .eq(config.min_frames()..=config.max_frames())
        {
            return Err(REFUSED);
        }
        Ok(Self {
            build: LoadedBuild::read(provenance).ok_or(REFUSED)?,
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
            registry.retire(key.0, key.1, handle)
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
    fn requires_each_integer_in_the_same_range_and_corroborated_load_identity() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let cfg = ProcessConfig::new(SampleRate::new(48_000).unwrap(), 128, 512).unwrap();
        let full = |p: &PluginProvenance, window| {
            CertifiedProcessRange::from_observations(p, &path, cfg, window, 7, 128..=512)
        };
        let p = provenance();
        assert!(full(&p, 256).is_ok());
        assert!(full(&p, 64).is_err());
        for sparse in [vec![128], vec![128, 512], vec![128, 128, 512]] {
            assert!(
                CertifiedProcessRange::from_observations(&p, &path, cfg, 256, 7, sparse).is_err()
            );
        }
        let mut altered = provenance();
        altered.abi = ProvenanceField::plugin_reported("clap".into());
        assert!(full(&altered, 256).is_err());
        let mut missing = provenance();
        missing.artifact = ProvenanceField::Unknown;
        assert!(full(&missing, 256).is_err());
        let mut misplaced = provenance();
        misplaced.host_mode = ProvenanceField::host_observed(PluginHostMode::InProcess);
        assert!(full(&misplaced, 256).is_err());
    }
}
