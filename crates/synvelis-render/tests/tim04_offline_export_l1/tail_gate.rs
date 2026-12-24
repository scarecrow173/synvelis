//! Real pinned first-party VST3/CLAP through the same master export as
//! production callers. The fixture's TIM04 attestation is not tail
//! authority: the gate uses its distinct live instance/state receipt.
//!
//! Run `mise run test-plugin-tail-current-lock <clean Ruviform checkout>` to
//! provision both generic runners plus the default VST3/CLAP fixtures from
//! the exact Ruviform source in Cargo.lock. The positive CLAP module is built
//! separately with `--no-default-features --features stateful-tail-fixture --lib`.
//! The harness supplies digest and revision receipts; the canonical TIM-04
//! export lane still excludes this focused tail suite.

use super::*;
use ruviform_plugin_core::{
    AdapterIdentity, ArtifactSha256, DeclaredTail, L1ArtifactLaunch, TailFact, wire,
};
use ruviform_plugin_host::L1ArtifactLauncher;
use std::collections::BTreeMap;
use synvelis_project::{ContentDigest, RoutingFault, RuntimeInstanceId};
use synvelis_render::error::{ExportError, PreflightError};
use synvelis_render::export::{
    L1TailExportCapture, L1TailExportError, export_master_with_explicit_l1_tail_limit,
    export_master_with_l1_tail, export_master_with_observed_l1_tail,
};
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
    MissingAttestation,
    KnownAttestation,
}

const CLAP_TAIL_MODULE: &str = "libruviform_plugin_test_clap.so";

#[derive(Clone, Copy)]
enum Subject {
    Vst3,
    ClapLegacy,
    ClapZeroTail,
}

impl Subject {
    fn scope(self) -> AttestedFixture {
        match self {
            Self::Vst3 => AttestedFixture::tim04(Format::Vst3),
            Self::ClapLegacy => AttestedFixture::tim04(Format::Clap),
            Self::ClapZeroTail => AttestedFixture {
                format: Format::Clap,
                descriptor: PluginDescriptor {
                    id: "org.ruviform-test.clap-test-stateful-tail",
                    name: "test_stateful_tail",
                    ..descriptor(Format::Clap)
                },
                span: ExportSpan {
                    range_end: OUTPUT_FRAMES as u64,
                    tail_frames: 0,
                },
                proof: Some((
                    "https://github.com/scarecrow173/ruviform/pull/1781",
                    "sv1048-stateful-clap-independent-wav-f32-v1",
                )),
            },
        }
    }

    fn require_live_tail(self, host: &mut PluginHost, handle: PluginHandle, state: &[u8]) {
        let expected = match self {
            Self::Vst3 => return,
            Self::ClapLegacy => TailFact::Unavailable,
            Self::ClapZeroTail => TailFact::Zero,
        };
        assert_eq!(state.len(), 20);
        assert_eq!(&state[..4], b"RFST");
        let observation = host.observe_l1_tail(handle).unwrap();
        let DeclaredTail::Snapshot(snapshot) = observation.declaration() else {
            panic!("expected the actual Activated CLAP declaration");
        };
        assert_eq!(snapshot.fact, expected);
        assert_eq!(snapshot.rate_hz.get(), RATE);
    }
}

struct Fixture {
    subject: Subject,
    runner: PathBuf,
    artifact: PathBuf,
    digest: ArtifactSha256,
    snapshot: RenderSnapshot,
    processor: ProcessorId,
    parallel: Option<ProcessorId>,
    source_id: SourceId,
    source_digest: String,
}

impl Fixture {
    fn new(root: &Path, subject: Subject) -> Self {
        assert_eq!(wire::WIRE_VERSION, 20);
        let revision = ruviform_revision();
        assert_eq!(env::var("SV1048_RF_RUNNER_REVISION").unwrap(), revision);
        let scope = subject.scope();
        let (runner, _) = match scope.format {
            Format::Vst3 => receipt("SV1048_VST3_RUNNER", "ruviform-plugin-vst3-artifact-runner"),
            Format::Clap => {
                assert!(env::var_os("RUVIFORM_RF1379_PROBE").is_none());
                receipt("SV1048_CLAP_RUNNER", "ruviform-plugin-clap-artifact-runner")
            }
        };
        let (artifact, digest) = match subject {
            Subject::Vst3 => receipt("SV1048_VST3_ARTIFACT", "libruviform_plugin_test_vst3.so"),
            Subject::ClapLegacy => receipt("SV1048_CLAP_ARTIFACT", CLAP_TAIL_MODULE),
            Subject::ClapZeroTail => {
                assert_eq!(
                    env::var("SV1048_CLAP_TAIL_FIXTURE_REVISION").unwrap(),
                    revision
                );
                let (artifact, digest) = receipt("SV1048_CLAP_TAIL_ARTIFACT", CLAP_TAIL_MODULE);
                if let Some(legacy) = env::var_os("SV1048_CLAP_ARTIFACT_SHA256") {
                    assert_ne!(legacy.as_os_str(), std::ffi::OsStr::new(digest.as_str()));
                }
                (artifact, digest)
            }
        };
        let (snapshot, processor, source_id, source_digest) =
            project_with_clip_and_processor(root, scope.descriptor);
        Self {
            subject,
            runner,
            artifact,
            digest,
            snapshot,
            processor,
            parallel: None,
            source_id,
            source_digest,
        }
    }

    fn add_parallel_silent_processor(&mut self) {
        let descriptor = self.subject.scope().descriptor;
        let mut controller = ProjectController::new(
            self.snapshot.project.clone(),
            Box::new(CounterIdGenerator::new(10_000)),
        );
        apply(
            &mut controller,
            ProjectOp::AddTrack {
                name: "parallel silence".into(),
            },
        );
        let track_id = *controller.live().tracks.keys().next_back().unwrap();
        apply(&mut controller, ProjectOp::AddTrackStrip { track_id });
        let strip_id = controller
            .live()
            .routing
            .strip_of_track(track_id)
            .unwrap()
            .id;
        apply(
            &mut controller,
            ProjectOp::InsertProcessor {
                strip_id,
                index: 0,
                name: "second dedicated stateful fixture".into(),
                binding: ProcessorBinding::Resolved(PluginRef {
                    descriptor: descriptor.id.into(),
                    version: descriptor.version.into(),
                    capability_revision: 0,
                }),
                sidechain_input: false,
            },
        );
        let processor = *controller
            .live()
            .routing
            .processors
            .keys()
            .next_back()
            .unwrap();
        assert_ne!(processor, self.processor);
        self.parallel = Some(processor);
        self.snapshot = RenderSnapshot::freeze(&controller, self.snapshot.media_root.clone());
    }

    fn host(
        &self,
        plans: BTreeMap<ProcessorId, Arc<TransportPlan<EventKind>>>,
        capture: Option<L1TailExportCapture>,
        case: Case,
        tail: TailPolicy,
    ) -> PluginHostProcessors {
        let subject = self.subject;
        let mut scope = subject.scope();
        if matches!(tail, TailPolicy::Estimated(_)) {
            // This test-owned scope is evaluated by the independent
            // length/PCM oracle below, not old Known-tail TIM04 evidence.
            scope.proof = Some((
                "https://github.com/scarecrow173/synvelis/issues/1445",
                "sv1445-explicit-limit-first-party-pcm-v1",
            ));
        }
        let launch = L1ArtifactLaunch::new(
            self.artifact.clone(),
            self.digest.clone(),
            AdapterIdentity::new(scope.format.label()).unwrap(),
        );
        let mut spec = L1ArtifactLauncher::new(
            scope.descriptor,
            self.runner.clone().into_os_string(),
            launch,
        )
        .out_of_process_spec();
        spec.isolation = OutOfProcessIsolation::Dedicated;
        spec.lookahead_blocks = LOOKAHEAD_BLOCKS;
        let mut host = PluginHost::new();
        host.register_out_of_process(spec).unwrap();
        let (source_id, source_digest) = (self.source_id, self.source_digest.clone());
        let artifact_sha = self.digest.as_str().to_owned();
        PluginHostProcessors::new(host).with_offline_attestation_source(
            move |host, handle, req: &ProcessorConnectRequest, cfg: &AttachConfig| {
                if matches!(case, Case::MissingAttestation) {
                    return None;
                }
                let state = coordinated_initial_state(host, handle);
                subject.require_live_tail(host, handle, &state);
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
                    panic!("expected resolved L1 fixture");
                };
                if let Some(capture) = &capture {
                    capture
                        .observe(
                            host,
                            PluginTailBinding {
                                // Frozen exports have no engine lineage. The RF
                                // control owner, not this sentinel, binds the live instance.
                                runtime: RuntimeInstanceId(0),
                                processor: req.processor.id,
                                binding_generation: req.generation + 1,
                                handle,
                                plugin: plugin.clone(),
                                artifact: OfflinePluginArtifact::BinarySha256(artifact_sha.clone()),
                                abi: scope.format.abi(),
                                host_mode: OfflineHostMode::L1,
                                state_digest: ContentDigest::sha256(&state),
                                format: cfg.port_format,
                            },
                        )
                        .unwrap();
                }
                let runtime_digest = full_export_digest_with_tail(
                    req.processor.id,
                    source_id,
                    &source_digest,
                    cfg.frame_base,
                    plans[&req.processor.id].as_ref(),
                    scope.span.range_end,
                    tail,
                );
                Some(fixture_attestation_with_tail(
                    scope,
                    cfg,
                    &artifact_sha,
                    &state,
                    &runtime_digest,
                    instance.token,
                    if matches!(case, Case::KnownAttestation) {
                        // Wrong typed scope, even WITH a correct actual
                        // Estimated transport/program digest.
                        TailSpec::Known(tail.frames())
                    } else {
                        match tail {
                            TailPolicy::None => TailSpec::None,
                            TailPolicy::Known(n) => TailSpec::Known(n),
                            TailPolicy::Estimated(n) => TailSpec::Estimated(n),
                        }
                    },
                ))
            },
        )
    }

    fn request(&self, root: &Path) -> ExportRequest {
        let mut request = export_request(root);
        let span = self.subject.scope().span;
        request.range_end = span.range_end;
        request.tail = Some(TailPolicy::Known(span.tail_frames));
        request
    }

    fn render(&self, request: &ExportRequest, case: Case, job: &ExportJob) -> ExportOutcome {
        self.render_mode(request, case, job, false)
    }

    fn render_limit(&self, request: &ExportRequest, case: Case, job: &ExportJob) -> ExportOutcome {
        self.render_mode(request, case, job, true)
    }

    fn render_mode(
        &self,
        request: &ExportRequest,
        case: Case,
        job: &ExportJob,
        limit: bool,
    ) -> ExportOutcome {
        let mutation = if matches!(case, Case::MutateState) {
            Some(self.parallel.unwrap_or(self.processor))
        } else {
            None
        };
        let plans = std::iter::once(self.processor)
            .chain(self.parallel)
            .map(|processor| (processor, tail_program(mutation == Some(processor))))
            .collect::<BTreeMap<_, _>>();
        let programs = plans
            .iter()
            .map(|(&processor, plan)| OfflineTransportEventProgram {
                processor,
                plan: Arc::clone(plan),
            })
            .collect::<Vec<_>>();
        let capture = matches!(case, Case::WrongGeneration).then(L1TailExportCapture::default);
        let tail = if limit {
            request.tail.unwrap_or(TailPolicy::None)
        } else {
            TailPolicy::Known(self.subject.scope().span.tail_frames)
        };
        let mut host = self.host(plans, capture.clone(), case, tail);
        if limit {
            export_master_with_explicit_l1_tail_limit(
                &self.snapshot,
                request,
                &programs,
                job,
                &mut host,
            )
        } else if let Some(capture) = capture {
            export_master_with_l1_tail(&self.snapshot, request, &programs, capture, job, &mut host)
        } else {
            export_master_with_observed_l1_tail(&self.snapshot, request, &programs, job, &mut host)
        }
    }
}

fn tail_program(mutate: bool) -> Arc<TransportPlan<EventKind>> {
    let base = TimeBase::sample_rate(RATE).unwrap();
    let mut builder = TransportPlanBuilder::new(base, PlanGeneration::new(1));
    if mutate {
        // Do not return gain to its original bytes before terminal capture.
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
    Arc::new(builder.build())
}

fn assert_independent_pcm(wav: &[u8]) {
    assert_independent_pcm_frames(wav, OUTPUT_FRAMES);
}

fn assert_independent_pcm_frames(wav: &[u8], frames: usize) {
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    let mut rest = &wav[12..];
    while let Some(header) = rest.get(..8) {
        let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let data = &rest[8..][..len];
        if &header[..4] == b"data" {
            assert_eq!(data.len(), frames * 2 * 4);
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
    let outcome = fixture.render(request, Case::Unchanged, &ExportJob::new());
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("unchanged state must pass final live tail check: {outcome:?}");
    };
    assert_eq!(receipt.render.frames_emitted, OUTPUT_FRAMES as u64);
    assert_eq!(
        receipt.render.tail_evidence,
        ruviform_audio::render::TailEvidence::Known
    );
    assert!(receipt.verified.reopened);
    let bytes = fs::read(&request.destination).unwrap();
    assert_independent_pcm(&bytes);
    bytes
}

#[test]
#[ignore = "requires the exact pinned RF VST3 generic runner and test_stateful receipts"]
fn live_tail_gate_publishes_same_state_and_bit_exact_pcm() {
    let scratch = Scratch::new("guarded-vst3-unchanged");
    let fixture = Fixture::new(&scratch.0, Subject::Vst3);
    require_same_state_export(&fixture, &fixture.request(&scratch.0));
}

#[test]
#[ignore = "requires the exact pinned RF VST3 generic runner and test_stateful receipts"]
fn live_tail_gate_keeps_last_good_on_real_state_mutation() {
    let scratch = Scratch::new("guarded-vst3-mutated");
    let fixture = Fixture::new(&scratch.0, Subject::Vst3);
    require_last_good_on_state_change(&fixture, &scratch.0);

    // Two real dedicated instances feed the same master on parallel
    // branches. Branch two has no input and changes only its own state:
    // the first branch's numerical PCM must still match the WAV oracle,
    // and a stale proof for the second owner must prevent publication.
    let parallel = Scratch::new("guarded-parallel-vst3-second-owner-mutation");
    let mut pair = Fixture::new(&parallel.0, Subject::Vst3);
    pair.add_parallel_silent_processor();
    require_last_good_on_state_change(&pair, &parallel.0);
    println!(
        "two independently attested VST3 owners: exact PCM, second-owner mutation retained last-good"
    );
}

fn require_last_good_on_state_change(fixture: &Fixture, root: &Path) {
    let mut request = fixture.request(root);
    let last_good = require_same_state_export(fixture, &request);
    let before_rejected = directory_names(root);

    request.replace_existing = true;
    let rejected = fixture.render(&request, Case::MutateState, &ExportJob::new());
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
        directory_names(root),
        before_rejected,
        "staged output also must be cleaned up"
    );
}

#[test]
#[ignore = "requires the exact pinned RF VST3 generic runner and test_stateful receipts"]
fn live_tail_gate_refuses_another_connection_generation_before_staging() {
    let scratch = Scratch::new("guarded-vst3-wrong-generation");
    let fixture = Fixture::new(&scratch.0, Subject::Vst3);
    let request = fixture.request(&scratch.0);
    let rejected = fixture.render(&request, Case::WrongGeneration, &ExportJob::new());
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

#[test]
#[ignore = "requires the exact pinned RF VST3 generic runner and test_stateful receipts"]
fn live_tail_gate_does_not_publish_without_independent_offline_attestation() {
    let scratch = Scratch::new("guarded-vst3-missing-attestation");
    let fixture = Fixture::new(&scratch.0, Subject::Vst3);
    let request = fixture.request(&scratch.0);
    let names = directory_names(&scratch.0);
    let rejected = fixture.render(&request, Case::MissingAttestation, &ExportJob::new());
    assert!(
        matches!(
            rejected,
            ExportOutcome::Failed {
                stage: ExportStage::Preflight,
                error: ExportError::Preflight(PreflightError::RoutingLowering {
                    fault: RoutingFault::OfflineCapabilityMismatch,
                    ..
                })
            }
        ),
        "automatic retrieval must not substitute for offline authority: {rejected:?}"
    );
    assert_eq!(directory_names(&scratch.0), names);
    assert!(!request.destination.exists());
}

fn directory_names(root: &Path) -> std::collections::BTreeSet<std::ffi::OsString> {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect()
}

#[test]
#[ignore = "requires exact pinned RF generic CLAP runner and test_stateful binary SHA receipts"]
fn live_tail_gate_refuses_real_clap_state_without_a_tail_extension() {
    let scratch = Scratch::new("guarded-clap-tail-unavailable");
    let fixture = Fixture::new(&scratch.0, Subject::ClapLegacy);
    let mut request = fixture.request(&scratch.0);
    request.replace_existing = true;
    write_fixture(&request.destination, 2, RATE, 16).unwrap();
    let last_good = fs::read(&request.destination).unwrap();
    let before_rejected = directory_names(&scratch.0);
    let job = ExportJob::new();

    let rejected = fixture.render(&request, Case::Unchanged, &job);
    assert!(
        matches!(
            rejected,
            ExportOutcome::Failed {
                stage: ExportStage::Preflight,
                error: ExportError::L1Tail(L1TailExportError::NonFinite),
            }
        ),
        "real state agreement does not turn a missing CLAP tail into zero: {rejected:?}"
    );
    assert_eq!((job.progress.completed(), job.progress.total()), (0, 0));
    assert_eq!(fs::read(&request.destination).unwrap(), last_good);
    assert_eq!(directory_names(&scratch.0), before_rejected);
}

#[test]
#[ignore = "requires the current-lock generic runner and separately built opt-in CLAP tail fixture"]
fn live_tail_gate_publishes_stateful_clap_zero_tail_and_bit_exact_pcm() {
    let scratch = Scratch::new("guarded-clap-zero-unchanged");
    let fixture = Fixture::new(&scratch.0, Subject::ClapZeroTail);
    require_same_state_export(&fixture, &fixture.request(&scratch.0));
}

#[test]
#[ignore = "requires the current-lock generic runner and separately built opt-in CLAP tail fixture"]
fn live_tail_gate_keeps_last_good_when_stateful_clap_gain_changes() {
    let scratch = Scratch::new("guarded-clap-zero-mutated");
    let fixture = Fixture::new(&scratch.0, Subject::ClapZeroTail);
    require_last_good_on_state_change(&fixture, &scratch.0);
}

#[test]
#[ignore = "requires exact pinned RF generic CLAP runner and test_stateful binary SHA receipts"]
fn live_tail_gate_explicit_cap_keeps_missing_extension_estimated_and_rejects_state_drift() {
    use ruviform_audio::render::TailEvidence;

    let scratch = Scratch::new("guarded-clap-explicit-limit");
    let fixture = Fixture::new(&scratch.0, Subject::ClapLegacy);
    let mut request = fixture.request(&scratch.0);
    request.replace_existing = true;
    write_fixture(&request.destination, 2, RATE, 16).unwrap();
    let original = fs::read(&request.destination).unwrap();
    let before = directory_names(&scratch.0);

    // Both entry points have an explicit policy boundary and refuse
    // rather than silently convert a Known request into a truncation.
    assert!(matches!(
        fixture.render_limit(&request, Case::Unchanged, &ExportJob::new()),
        ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            error: ExportError::L1Tail(L1TailExportError::UnsupportedShape),
        }
    ));
    request.tail = Some(TailPolicy::Estimated(TAIL));
    assert!(matches!(
        fixture.render(&request, Case::Unchanged, &ExportJob::new()),
        ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            error: ExportError::L1Tail(L1TailExportError::UnsupportedShape),
        }
    ));
    // Same numeric span, different scope quality: no Known attestation
    // may qualify an Estimated execution.
    let wrong = fixture.render_limit(&request, Case::KnownAttestation, &ExportJob::new());
    assert!(
        matches!(
            wrong,
            ExportOutcome::Failed {
                stage: ExportStage::Preflight,
                error: ExportError::Preflight(PreflightError::OfflineAttestationScope { .. }),
            }
        ),
        "{wrong:?}"
    );
    assert_eq!(fs::read(&request.destination).unwrap(), original);
    assert_eq!(directory_names(&scratch.0), before);

    // This is the actual missing-extension CLAP, not a fixture
    // returning a synthetic zero or a finite declaration.
    let frames = RANGE_END + TAIL / 2;
    request.tail = Some(TailPolicy::Estimated(TAIL / 2));
    let result = fixture.render_limit(&request, Case::Unchanged, &ExportJob::new());
    let ExportOutcome::Completed { receipt } = result else {
        panic!("explicit limit should complete only as Estimated: {result:?}");
    };
    assert_eq!(receipt.render.frames_emitted, frames);
    assert_eq!(receipt.render.range_end_with_tail, frames);
    assert_eq!(receipt.render.tail_evidence, TailEvidence::Estimated);
    assert_eq!(receipt.capability.tail_evidence, TailEvidence::Estimated);
    assert!(receipt.verified.reopened);
    let accepted = fs::read(&request.destination).unwrap();
    assert_independent_pcm_frames(&accepted, usize::try_from(frames).unwrap());

    // The explicit cap no longer demands a finite tail, but does not relax
    // owner, state, scope, or sealed publication/rollback checks.
    let changed = fixture.render_limit(&request, Case::MutateState, &ExportJob::new());
    assert!(
        matches!(
            changed,
            ExportOutcome::Failed {
                stage: ExportStage::Verify,
                error: ExportError::L1Tail(L1TailExportError::Evidence(
                    L1PluginTailError::StateMismatch
                )),
            }
        ),
        "{changed:?}"
    );
    assert_eq!(fs::read(&request.destination).unwrap(), accepted);
    assert_eq!(directory_names(&scratch.0), before);
}
