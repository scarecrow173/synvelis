//! Real pinned first-party VST3 through the same master export as production
//! callers. The fixture's TIM04 attestation is not the tail authority: the
//! gate must obtain and re-read its distinct live instance/state receipt.

use super::*;
use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, L1ArtifactLaunch, wire};
use ruviform_plugin_host::L1ArtifactLauncher;
use synvelis_project::{ContentDigest, RuntimeInstanceId};
use synvelis_render::error::ExportError;
use synvelis_render::export::{L1TailExportCapture, L1TailExportError, export_master_with_l1_tail};
use synvelis_render::job::ExportStage;
use synvelis_render::plugin_tail::{L1PluginTailError, PluginTailBinding};

fn receipt(variable: &str, expected_name: &str) -> (PathBuf, ArtifactSha256) {
    let path = PathBuf::from(env::var_os(variable).expect(variable))
        .canonicalize()
        .unwrap();
    assert_eq!(
        path.file_name().and_then(std::ffi::OsStr::to_str),
        Some(expected_name)
    );
    let key = format!("{variable}_SHA256");
    let digest = ArtifactSha256::new(env::var(&key).expect(&key)).unwrap();
    assert_eq!(sha256_hex(&fs::read(&path).unwrap()), digest.as_str());
    (path, digest)
}

#[derive(Clone, Copy)]
enum Case {
    Unchanged,
    MutateState,
    WrongGeneration,
}

struct Fixture {
    runner: PathBuf,
    artifact: PathBuf,
    digest: ArtifactSha256,
    snapshot: RenderSnapshot,
    processor: ProcessorId,
    source_id: SourceId,
    source_digest: String,
}

impl Fixture {
    fn new(root: &Path) -> Self {
        assert_eq!(wire::WIRE_VERSION, 19);
        let (runner, _) = receipt("SV1048_VST3_RUNNER", "ruviform-plugin-vst3-artifact-runner");
        let (artifact, digest) = receipt("SV1048_VST3_ARTIFACT", "libruviform_plugin_test_vst3.so");
        let (snapshot, processor, source_id, source_digest) =
            project_with_clip_and_processor(root, descriptor(Format::Vst3));
        Self {
            runner,
            artifact,
            digest,
            snapshot,
            processor,
            source_id,
            source_digest,
        }
    }

    fn host(
        &self,
        plan: Arc<TransportPlan<EventKind>>,
        capture: L1TailExportCapture,
        case: Case,
    ) -> PluginHostProcessors {
        let d = descriptor(Format::Vst3);
        let launch = L1ArtifactLaunch::new(
            self.artifact.clone(),
            self.digest.clone(),
            AdapterIdentity::new("vst3").unwrap(),
        );
        let mut spec = L1ArtifactLauncher::new(d, self.runner.clone().into_os_string(), launch)
            .out_of_process_spec();
        spec.isolation = OutOfProcessIsolation::Dedicated;
        spec.lookahead_blocks = LOOKAHEAD_BLOCKS;
        let mut host = PluginHost::new();
        host.register_out_of_process(spec).unwrap();
        let (source_id, source_digest) = (self.source_id, self.source_digest.clone());
        let artifact_sha = self.digest.as_str().to_owned();
        PluginHostProcessors::new(host).with_offline_attestation_source(
            move |host, handle, req: &ProcessorConnectRequest, cfg: &AttachConfig| {
                let state = coordinated_initial_state(host, handle);
                let HostReply::Provenance { provenance } = host
                    .execute(HostCommand::QueryProvenance { handle })
                    .unwrap()
                else {
                    panic!("expected live host provenance");
                };
                let ProvenanceField::Value {
                    authority: ProvenanceAuthority::HostObserved,
                    value: instance,
                } = provenance.instance
                else {
                    panic!("expected the host-issued instance");
                };
                let ProcessorBinding::Resolved(plugin) = &req.processor.binding else {
                    panic!("expected resolved VST3 fixture");
                };
                capture
                    .observe(
                        host,
                        PluginTailBinding {
                            // Frozen exports have no engine lineage. The RF
                            // control owner, not this sentinel, binds the live instance.
                            runtime: RuntimeInstanceId(0),
                            processor: req.processor.id,
                            binding_generation: if matches!(case, Case::WrongGeneration) {
                                req.generation + 1
                            } else {
                                req.generation
                            },
                            handle,
                            plugin: plugin.clone(),
                            artifact: OfflinePluginArtifact::BinarySha256(artifact_sha.clone()),
                            abi: OfflinePluginAbi::Vst3,
                            host_mode: OfflineHostMode::L1,
                            state_digest: ContentDigest::sha256(&state),
                            format: cfg.port_format,
                        },
                    )
                    .unwrap();
                let runtime_digest = full_export_digest(
                    req.processor.id,
                    source_id,
                    &source_digest,
                    cfg.frame_base,
                    plan.as_ref(),
                );
                Some(fixture_attestation(
                    Format::Vst3,
                    cfg,
                    &artifact_sha,
                    &state,
                    &runtime_digest,
                    instance.token,
                ))
            },
        )
    }

    fn render(&self, request: &ExportRequest, case: Case) -> ExportOutcome {
        let base = TimeBase::sample_rate(RATE).unwrap();
        let mut builder = TransportPlanBuilder::new(base, PlanGeneration::new(1));
        if matches!(case, Case::MutateState) {
            // Do not return the gain to its initial value. The actual
            // processed state must be different at the terminal capture.
            builder
                .event(
                    MediaTime::new(137, base),
                    0,
                    EventKind::ParamValue(ParamEvent {
                        param_id: ParamId(0),
                        value: ParamValue::new(0.375).unwrap(),
                    }),
                )
                .unwrap();
        }
        let plan = Arc::new(builder.build());
        let capture = L1TailExportCapture::default();
        let mut host = self.host(Arc::clone(&plan), capture.clone(), case);
        let programs = [OfflineTransportEventProgram {
            processor: self.processor,
            plan,
        }];
        export_master_with_l1_tail(
            &self.snapshot,
            request,
            &programs,
            capture,
            &ExportJob::new(),
            &mut host,
        )
    }
}

fn assert_independent_pcm(wav: &[u8]) {
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    let mut rest = &wav[12..];
    while let Some(header) = rest.get(..8) {
        let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let data = &rest[8..][..len];
        if &header[..4] == b"data" {
            assert_eq!(data.len(), OUTPUT_FRAMES * 2 * 4);
            let (samples, _) = data.as_chunks::<4>();
            for (index, &encoded) in samples.iter().enumerate() {
                let actual = u32::from_le_bytes(encoded);
                assert_eq!(actual, fixture_sample_f32(index % 2, index / 2).to_bits());
            }
            return;
        }
        rest = &rest[8 + len + (len % 2)..];
    }
    panic!("published WAV has no data chunk");
}

fn require_same_state_export(fixture: &Fixture, request: &ExportRequest) -> Vec<u8> {
    let outcome = fixture.render(request, Case::Unchanged);
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("unchanged state must pass final live tail check: {outcome:?}");
    };
    assert_eq!(receipt.render.frames_emitted, OUTPUT_FRAMES as u64);
    assert!(receipt.verified.reopened);
    let bytes = fs::read(&request.destination).unwrap();
    assert_independent_pcm(&bytes);
    bytes
}

#[test]
#[ignore = "requires the exact pinned RF VST3 generic runner and test_stateful receipts"]
fn live_tail_gate_publishes_same_state_and_bit_exact_pcm() {
    let scratch = Scratch::new("guarded-vst3-unchanged");
    let fixture = Fixture::new(&scratch.0);
    require_same_state_export(&fixture, &export_request(&scratch.0));
}

#[test]
#[ignore = "requires the exact pinned RF VST3 generic runner and test_stateful receipts"]
fn live_tail_gate_keeps_last_good_on_real_state_mutation() {
    let scratch = Scratch::new("guarded-vst3-mutated");
    let fixture = Fixture::new(&scratch.0);
    let mut request = export_request(&scratch.0);
    let last_good = require_same_state_export(&fixture, &request);
    let names = || {
        fs::read_dir(&scratch.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before_rejected = names();

    request.replace_existing = true;
    let rejected = fixture.render(&request, Case::MutateState);
    assert!(
        matches!(
            rejected,
            ExportOutcome::Failed {
                stage: ExportStage::Verify,
                error: ExportError::L1Tail(L1TailExportError::Evidence(
                    L1PluginTailError::StateMismatch
                )),
            }
        ),
        "expected a final state refusal without a completion receipt: {rejected:?}"
    );
    assert_eq!(fs::read(&request.destination).unwrap(), last_good);
    assert_eq!(
        names(),
        before_rejected,
        "staged output also must be cleaned up"
    );
}

#[test]
#[ignore = "requires the exact pinned RF VST3 generic runner and test_stateful receipts"]
fn live_tail_gate_refuses_another_connection_generation_before_staging() {
    let scratch = Scratch::new("guarded-vst3-wrong-generation");
    let fixture = Fixture::new(&scratch.0);
    let request = export_request(&scratch.0);
    let rejected = fixture.render(&request, Case::WrongGeneration);
    assert!(
        matches!(
            rejected,
            ExportOutcome::Failed {
                stage: ExportStage::Preflight,
                error: ExportError::L1Tail(L1TailExportError::BindingMismatch),
            }
        ),
        "expected admission refusal for a mismatched generation: {rejected:?}"
    );
    assert!(!request.destination.exists());
}
