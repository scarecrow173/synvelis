//! TIM-04 (issue #128): offline plugin-state recipe — the render
//! preflight quality gate and receipt evidence.
//!
//! `Strict` + non-exact-eligible per-processor evidence refuses the
//! export at the preflight stage — before any staged destination
//! exists. Coverage is by processor identity, not count: missing,
//! duplicated, stale-binding or externally-unpinned records all fail
//! closed. `Standard` passes and records the evidence verbatim on
//! the receipt; degraded quality is never upgraded to an exact claim.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio::typed::{GraphProcessor, NodeIo};
use ruviform_rt::RtContext;
use synvelis_player::EngineConfig;
use synvelis_player::StaticProcessorHost;
use synvelis_player::fixture::write_fixture;
use synvelis_player::import::{ImportOutcome, ImportRequest, import_local};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, ContentDigest, CounterIdGenerator, LaneId,
    MediaDuration, MediaTimeValue, PlaybackMapping, PluginStateBinding, PluginStateEvidence,
    PluginStateExternalDependencyEvidence, PluginStateFailureKind, PluginStateOutcome,
    PluginStateQualitySummary, PluginStateReceipt, PluginStateRecord, Processor, ProcessorBinding,
    ProcessorId, Project, ProjectController, ProjectId, ProjectOp, ProjectRevision, SourceFrame,
    SourceId, SourceRange, StateCaptureQuality, StateQualityPolicy, TimeAnchor,
};
use synvelis_render::{
    ExportError, ExportJob, ExportOutcome, ExportRequest, ExportStage, OfflineRenderSupport,
    OutputHooks, PluginStateEvidenceRecipe, PluginStateRecipe, PreflightError, RenderSnapshot,
    TailPolicy, export, export_with_host, preflight::preflight_static,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "synvelis-tim04-{name}-{}-{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(9), "tim04"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(cmd(c, op)).unwrap()
}

fn media_placement(start: i64, end: i64, rate: u32) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Absolute(MediaTimeValue::new(start, 1, rate).unwrap()),
        extent: ClipExtent::Absolute(MediaDuration::new(end - start, 1, rate).unwrap()),
    }
}

fn natural_playback(offset: u64, frames: u64) -> ClipPlayback {
    ClipPlayback {
        source_region: SourceRange::try_new(
            SourceFrame::new(i64::try_from(offset).unwrap()).unwrap(),
            SourceFrame::new(i64::try_from(offset + frames).unwrap()).unwrap(),
        )
        .unwrap(),
        mapping: PlaybackMapping::Natural,
    }
}

fn import(c: &mut ProjectController, root: &Path, path: &Path) -> ImportOutcome {
    import_local(
        c,
        &ImportRequest {
            path: path.to_path_buf(),
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
}

fn lane(c: &mut ProjectController) -> LaneId {
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next().unwrap();
    apply(c, ProjectOp::AddLane { track_id: track });
    let lane = *c.live().lanes.keys().next().unwrap();
    // Semantic lowering requires every clip's track to own a strip.
    let owner = c.live().lanes[&lane].track_id;
    if c.live().routing.strip_of_track(owner).is_none() {
        apply(c, ProjectOp::AddTrackStrip { track_id: owner });
    }
    lane
}

fn add_clip(
    c: &mut ProjectController,
    lane: LaneId,
    source_id: SourceId,
    start: i64,
    end: i64,
    rate: u32,
    offset: u64,
) {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id,
            placement: media_placement(start, end, rate),
            playback: natural_playback(offset, u64::try_from(end - start).unwrap()),
        },
    );
}

fn engine(rate: u32, channels: u16, block: usize) -> EngineConfig {
    EngineConfig {
        sample_rate: rate,
        channels,
        block_frames: block,
    }
}

fn request(destination: PathBuf, plugin_state: Option<PluginStateEvidenceRecipe>) -> ExportRequest {
    ExportRequest {
        engine: engine(48_000, 1, 256),
        range_start: 0,
        range_end: 512,
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination,
        replace_existing: false,
        wire_format: ruviform_audio_core::SampleFormat::S16,
        inserts: Vec::new(),
        max_block: 256,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state,
    }
}

fn failed(outcome: ExportOutcome) -> (ExportStage, ExportError) {
    match outcome {
        ExportOutcome::Failed { stage, error } => (stage, error),
        other => panic!("expected Failed, got {other:?}"),
    }
}

/// One verified clip — the minimal renderable project.
fn basic_fixture(root: &Path) -> (ProjectController, SourceId) {
    let wav = root.join("s.wav");
    write_fixture(&wav, 1, 48_000, 1_024).unwrap();
    let mut c = controller();
    let out = import(&mut c, root, &wav);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, out.commit.source_id, 0, 512, 48_000, 0);
    (c, out.commit.source_id)
}

/// The minimal renderable project plus `count` resolved plugin
/// processors on the clip track's strip.
fn fixture_with_processors(root: &Path, count: usize) -> (ProjectController, SourceId) {
    let (mut c, source_id) = basic_fixture(root);
    let track = *c.live().tracks.keys().next().unwrap();
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    for index in 0..count {
        apply(
            &mut c,
            ProjectOp::InsertProcessor {
                strip_id: strip,
                index,
                name: format!("fx{index}"),
                binding: ProcessorBinding::Resolved(synvelis_project::PluginRef {
                    descriptor: format!("test-plugin-{index}"),
                    version: "1.0".into(),
                    capability_revision: 1,
                }),
                sidechain_input: false,
            },
        );
    }
    (c, source_id)
}

fn controller_with_processors(count: usize) -> ProjectController {
    let mut c = controller();
    apply(&mut c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    for index in 0..count {
        apply(
            &mut c,
            ProjectOp::InsertProcessor {
                strip_id: strip,
                index,
                name: format!("fx{index}"),
                binding: ProcessorBinding::Resolved(synvelis_project::PluginRef {
                    descriptor: format!("test-plugin-{index}"),
                    version: "1.0".into(),
                    capability_revision: 1,
                }),
                sidechain_input: false,
            },
        );
    }
    c
}

// ------------------------------------------------------------------
// Evidence builders — `PluginStateEvidence` is the Issue #128
// structured per-processor shape the recipe now carries.
// ------------------------------------------------------------------

fn captured(quality: StateCaptureQuality) -> PluginStateOutcome {
    PluginStateOutcome::Captured {
        quality,
        blob_digest: ContentDigest::sha256(b"plugin-state"),
        blob_len: 13,
    }
}

/// The binding identity a capture would record for `processor`,
/// derived from the project's authored `PluginRef` so evidence
/// matches unless a test deliberately skews it.
fn binding_for(processor: &Processor) -> PluginStateBinding {
    let ProcessorBinding::Resolved(plugin) = &processor.binding else {
        panic!("fixture processor must be resolved");
    };
    PluginStateBinding {
        descriptor: plugin.descriptor.clone(),
        version: plugin.version.clone(),
        capability_revision: plugin.capability_revision,
        host_runtime_instance: "test-host".into(),
        graph_generation: 1,
    }
}

/// Evidence for the `index`-th processor (`BTreeMap` order) of `c`.
fn record_at(
    c: &ProjectController,
    index: usize,
    outcome: PluginStateOutcome,
) -> PluginStateEvidence {
    let processor = c
        .live()
        .routing
        .processors
        .values()
        .nth(index)
        .expect("fixture processor");
    PluginStateEvidence {
        processor_id: processor.id,
        binding: Some(binding_for(processor)),
        project_revision: c.live_revision().0,
        stored_at: "test".into(),
        outcome,
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
    }
}

/// One exact-eligible evidence record per live processor.
fn exact_records(c: &ProjectController) -> Vec<PluginStateEvidence> {
    (0..c.live().routing.processors.len())
        .map(|index| record_at(c, index, captured(StateCaptureQuality::Coordinated)))
        .collect()
}

fn recipe(
    policy: StateQualityPolicy,
    records: Vec<PluginStateEvidence>,
) -> PluginStateEvidenceRecipe {
    PluginStateEvidenceRecipe {
        policy,
        records,
        manifest_digest: None,
    }
}

/// A `GraphProcessor` pass-through reporting `Verified` offline
/// support — lets `export_with_host` render resolved chain
/// processors without a real plugin.
struct VerifiedPass;

impl GraphProcessor for VerifiedPass {
    fn latency(&self) -> u32 {
        0
    }

    fn offline_support(&self) -> OfflineRenderSupport {
        OfflineRenderSupport::Verified
    }

    fn process(&mut self, io: &mut NodeIo<'_>, _: &RtContext) {
        let input = io.input(0).unwrap();
        let mut output = io.output(0).unwrap();
        for channel in 0..input.channels() {
            let src = input.channel(channel).unwrap();
            let dst = output.channel_mut(channel).unwrap();
            for (out, &sample) in dst.iter_mut().zip(src) {
                *out = sample;
            }
        }
    }
}

fn processor_ids(c: &ProjectController) -> Vec<ProcessorId> {
    c.live().routing.processors.keys().copied().collect()
}

// ------------------------------------------------------------------
// Preflight gate matrix — `preflight_static` is the first stage and
// touches no destination; the gate ordering is what the e2e below
// proves end-to-end.
// ------------------------------------------------------------------

#[test]
fn strict_rejects_every_non_exact_class() {
    let root = scratch("gate");
    let c = controller_with_processors(2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    for records in [
        // One BestEffort among exact records.
        vec![
            record_at(&c, 0, captured(StateCaptureQuality::Coordinated)),
            record_at(&c, 1, captured(StateCaptureQuality::BestEffort)),
        ],
        // One Unsupported among exact records.
        vec![
            record_at(&c, 0, captured(StateCaptureQuality::Coordinated)),
            record_at(&c, 1, PluginStateOutcome::Unsupported),
        ],
        // One typed failure among exact records.
        vec![
            record_at(&c, 0, captured(StateCaptureQuality::Coordinated)),
            record_at(
                &c,
                1,
                PluginStateOutcome::Failed {
                    kind: PluginStateFailureKind::Crashed,
                },
            ),
        ],
    ] {
        let req = request(
            root.join("out.wav"),
            Some(recipe(StateQualityPolicy::Strict, records)),
        );
        let result = preflight_static(&snapshot, &req);
        assert!(
            matches!(result, Err(PreflightError::PluginStateQuality { .. })),
            "expected PluginStateQuality, got {result:?}"
        );
    }
}

#[test]
fn strict_accepts_exact_and_standard_passes_degraded() {
    let root = scratch("gate2");
    let c = controller();
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Vacuous coverage: no processors, no records.
    let exact = request(
        root.join("a.wav"),
        Some(recipe(StateQualityPolicy::Strict, Vec::new())),
    );
    assert!(preflight_static(&snapshot, &exact).is_ok());

    // Standard never gates — degraded evidence reaches the receipt.
    let degraded = request(
        root.join("b.wav"),
        Some(recipe(
            StateQualityPolicy::Standard,
            vec![PluginStateEvidence {
                processor_id: ProcessorId::new(999),
                binding: None,
                project_revision: 0,
                stored_at: "test".into(),
                outcome: captured(StateCaptureQuality::BestEffort),
                external_dependencies: PluginStateExternalDependencyEvidence::Unknown,
            }],
        )),
    );
    assert!(preflight_static(&snapshot, &degraded).is_ok());

    // No recipe — unchanged behavior.
    let plain = request(root.join("c.wav"), None);
    assert!(preflight_static(&snapshot, &plain).is_ok());
}

#[test]
fn strict_requires_exact_processor_coverage() {
    let root = scratch("coverage-gate");

    // Evidence naming a processor absent from the project refuses —
    // even when the record count happens to match nothing else.
    let c = controller();
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let wrong_project = request(
        root.join("wrong.wav"),
        Some(recipe(
            StateQualityPolicy::Strict,
            vec![PluginStateEvidence {
                processor_id: ProcessorId::new(999),
                binding: None,
                project_revision: 0,
                stored_at: "test".into(),
                outcome: captured(StateCaptureQuality::Coordinated),
                external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
            }],
        )),
    );
    assert!(matches!(
        preflight_static(&snapshot, &wrong_project),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // Full exact coverage passes.
    let c = controller_with_processors(2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let covered = request(
        root.join("covered.wav"),
        Some(recipe(StateQualityPolicy::Strict, exact_records(&c))),
    );
    assert!(preflight_static(&snapshot, &covered).is_ok());

    // Missing one of two processors refuses — count alone is not
    // coverage evidence.
    let partial = request(
        root.join("partial.wav"),
        Some(recipe(
            StateQualityPolicy::Strict,
            vec![record_at(&c, 0, captured(StateCaptureQuality::Coordinated))],
        )),
    );
    assert!(matches!(
        preflight_static(&snapshot, &partial),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_same_count_wrong_processor_ids() {
    let root = scratch("id-coverage");
    let c = controller_with_processors(2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let ids = processor_ids(&c);

    // Two records, two project processors — but one record names a
    // processor the project does not have. Count equality must not
    // pass: coverage is by processor identity.
    let mut records = exact_records(&c);
    records[1].processor_id = ProcessorId::new(999_999);
    assert_ne!(records[1].processor_id, ids[1]);
    let req = request(
        root.join("swap.wav"),
        Some(recipe(StateQualityPolicy::Strict, records)),
    );
    assert!(matches!(
        preflight_static(&snapshot, &req),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_duplicate_processor_records() {
    let root = scratch("dup");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    let mut records = exact_records(&c);
    records.push(records[0].clone());
    let req = request(
        root.join("dup.wav"),
        Some(recipe(StateQualityPolicy::Strict, records)),
    );
    assert!(matches!(
        preflight_static(&snapshot, &req),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_stale_or_missing_binding_identity() {
    let root = scratch("binding");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Captured record without capture-time binding cannot prove it
    // is not stale — Strict refuses.
    let mut no_binding = exact_records(&c);
    no_binding[0].binding = None;
    let req = request(
        root.join("nobind.wav"),
        Some(recipe(StateQualityPolicy::Strict, no_binding)),
    );
    assert!(matches!(
        preflight_static(&snapshot, &req),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // A different plugin version under the same processor is stale
    // evidence — Strict refuses rather than attach old state to a
    // rebound plugin.
    let mut stale = exact_records(&c);
    stale[0].binding.as_mut().unwrap().version = "2.0".into();
    let req = request(
        root.join("stale.wav"),
        Some(recipe(StateQualityPolicy::Strict, stale)),
    );
    assert!(matches!(
        preflight_static(&snapshot, &req),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // Same for a capability revision change.
    let mut stale_cap = exact_records(&c);
    stale_cap[0].binding.as_mut().unwrap().capability_revision = 99;
    let req = request(
        root.join("cap.wav"),
        Some(recipe(StateQualityPolicy::Strict, stale_cap)),
    );
    assert!(matches!(
        preflight_static(&snapshot, &req),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_non_exact_external_dependencies() {
    let root = scratch("deps");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Exact-quality capture whose external dependency evidence is
    // unknown cannot support an exact offline claim.
    let mut records = exact_records(&c);
    records[0].external_dependencies = PluginStateExternalDependencyEvidence::Unknown;
    let req = request(
        root.join("deps.wav"),
        Some(recipe(StateQualityPolicy::Strict, records)),
    );
    assert!(matches!(
        preflight_static(&snapshot, &req),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_unresolved_project_binding() {
    let root = scratch("unresolved");
    let mut c = controller();
    apply(&mut c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fx".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "missing-plugin".into(),
            },
            sidechain_input: false,
        },
    );
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // An unresolved project binding can never prove the evidence's
    // plugin identity — Strict refuses even a well-formed record.
    let processor = c.live().routing.processors.values().next().unwrap();
    let record = PluginStateEvidence {
        processor_id: processor.id,
        binding: Some(PluginStateBinding {
            descriptor: "missing-plugin".into(),
            version: "1.0".into(),
            capability_revision: 1,
            host_runtime_instance: "test-host".into(),
            graph_generation: 1,
        }),
        project_revision: c.live_revision().0,
        stored_at: "test".into(),
        outcome: captured(StateCaptureQuality::Coordinated),
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
    };
    let req = request(
        root.join("unresolved.wav"),
        Some(recipe(StateQualityPolicy::Strict, vec![record])),
    );
    assert!(matches!(
        preflight_static(&snapshot, &req),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

// ------------------------------------------------------------------
// End-to-end: the gate fires before any output byte exists; Standard
// records the recipe verbatim on the terminal receipt.
// ------------------------------------------------------------------

#[test]
fn strict_export_fails_at_preflight_before_destination() {
    let root = scratch("e2e-strict");
    let (c, _src) = fixture_with_processors(&root, 2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // One BestEffort record among otherwise exact evidence.
    let mut records = exact_records(&c);
    records[1].outcome = captured(StateCaptureQuality::BestEffort);
    let dest = root.join("strict.wav");
    let req = request(
        dest.clone(),
        Some(recipe(StateQualityPolicy::Strict, records)),
    );
    let job = ExportJob::new();
    let (stage, err) = failed(export(&snapshot, &req, OutputHooks::default(), &job));
    assert_eq!(stage, ExportStage::Preflight);
    assert!(matches!(
        err,
        ExportError::Preflight(PreflightError::PluginStateQuality { .. })
    ));
    // Nothing was staged or published — the destination never existed.
    assert!(!dest.exists());
}

#[test]
fn standard_export_completes_and_records_evidence_verbatim() {
    let root = scratch("e2e-standard");
    let (c, _src) = basic_fixture(&root);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Standard records whatever evidence the caller supplies —
    // including records for processors the project does not have.
    // Nothing is upgraded to an exact claim.
    let records = vec![
        PluginStateEvidence {
            processor_id: ProcessorId::new(1),
            binding: None,
            project_revision: 0,
            stored_at: "test".into(),
            outcome: captured(StateCaptureQuality::Coordinated),
            external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
        },
        PluginStateEvidence {
            processor_id: ProcessorId::new(2),
            binding: None,
            project_revision: 0,
            stored_at: "test".into(),
            outcome: captured(StateCaptureQuality::BestEffort),
            external_dependencies: PluginStateExternalDependencyEvidence::Unknown,
        },
    ];
    let dest = root.join("standard.wav");
    let req = request(
        dest.clone(),
        Some(recipe(StateQualityPolicy::Standard, records)),
    );
    let job = ExportJob::new();
    let outcome = export(&snapshot, &req, OutputHooks::default(), &job);
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("expected Completed, got {outcome:?}");
    };
    let recorded = receipt.plugin_state.expect("recipe evidence on receipt");
    assert_eq!(recorded.policy, StateQualityPolicy::Standard);
    assert_eq!(recorded.records.len(), 2);
    let summary = recorded.summary();
    assert_eq!(summary.processors, 2);
    assert_eq!(summary.exact, 1);
    assert_eq!(summary.degraded, 1);
    // The degraded record stays degraded — never an exact claim.
    assert!(!summary.exact_eligible());
    assert!(dest.exists());
}

#[test]
fn strict_export_with_exact_evidence_completes() {
    let root = scratch("e2e-exact");
    let (c, _src) = fixture_with_processors(&root, 2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Host-provisioned Verified processors let the resolved chain
    // processors actually render; the Strict evidence gate passes
    // because every record is exact and identity-consistent.
    let mut host = StaticProcessorHost::new();
    for id in processor_ids(&c) {
        host.insert(id, Box::new(VerifiedPass));
    }

    let dest = root.join("exact.wav");
    let req = request(
        dest.clone(),
        Some(recipe(StateQualityPolicy::Strict, exact_records(&c))),
    );
    let job = ExportJob::new();
    let outcome = export_with_host(&snapshot, &req, OutputHooks::default(), &job, &mut host);
    assert!(outcome.is_completed(), "got {outcome:?}");
    let ExportOutcome::Completed { receipt } = outcome else {
        unreachable!()
    };
    let recorded = receipt.plugin_state.expect("recipe evidence on receipt");
    assert_eq!(recorded.records.len(), 2);
    assert!(recorded.summary().exact_eligible());
    assert!(dest.exists());
}

#[test]
fn recipe_from_save_receipt_carries_structured_evidence() {
    let root = scratch("from-receipt");
    let (c, _src) = fixture_with_processors(&root, 1);
    let ids = processor_ids(&c);

    // A minimal save receipt shaped like `PluginStateSession::save`
    // output — the recipe constructor must carry every structured
    // field through, not just the aggregate counts.
    let record = PluginStateRecord {
        processor_id: ids[0],
        binding: Some(PluginStateBinding {
            descriptor: "test-plugin-0".into(),
            version: "1.0".into(),
            capability_revision: 1,
            host_runtime_instance: "host-7".into(),
            graph_generation: 3,
        }),
        project_revision: 41,
        stored_at: "2026-12-10T00:00:00Z".into(),
        outcome: captured(StateCaptureQuality::Quiescent),
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
        detail: Some("diagnostic".into()),
    };
    let summary = PluginStateQualitySummary::of(std::slice::from_ref(&record));
    let receipt = PluginStateReceipt {
        manifest_name: Some("ps-abc.json".into()),
        manifest_digest: Some(ContentDigest::sha256(b"manifest")),
        project_revision: 41,
        project_head: Some("head".into()),
        policy: StateQualityPolicy::Standard,
        records: vec![record],
        summary,
        reconciled: false,
    };

    let recipe = PluginStateEvidenceRecipe::from_save_receipt(&receipt, StateQualityPolicy::Strict);
    assert_eq!(recipe.policy, StateQualityPolicy::Strict);
    assert_eq!(recipe.manifest_digest, receipt.manifest_digest);
    assert_eq!(recipe.records.len(), 1);
    let evidence = &recipe.records[0];
    assert_eq!(evidence.processor_id, ids[0]);
    assert_eq!(evidence.project_revision, 41);
    assert_eq!(evidence.stored_at, "2026-12-10T00:00:00Z");
    assert_eq!(evidence.quality(), Some(StateCaptureQuality::Quiescent));
    assert!(evidence.exact_eligible());
    // Diagnostics stay on the record — evidence never carries them.
    assert!(recipe.summary().exact_eligible());
    // The aggregate is derived from the authoritative records — there
    // is no stored mirror that could diverge from them.
    assert_eq!(
        recipe.summary(),
        PluginStateQualitySummary::of_evidence(&recipe.records)
    );
}

#[test]
fn legacy_plugin_state_recipe_literal_still_compiles() {
    // The pre-evidence public shape is frozen: existing consumers'
    // `PluginStateRecipe { policy, evidence, manifest_digest }`
    // literals and field reads must keep compiling (additive API).
    let summary = PluginStateQualitySummary {
        processors: 1,
        exact: 1,
        degraded: 0,
        unsupported: 0,
        failed: 0,
    };
    let digest = ContentDigest::sha256(b"manifest");
    let recipe = PluginStateRecipe {
        policy: StateQualityPolicy::Standard,
        evidence: summary,
        manifest_digest: Some(digest),
    };
    assert_eq!(recipe.policy, StateQualityPolicy::Standard);
    assert_eq!(recipe.evidence.processors, 1);
    assert!(recipe.evidence.exact_eligible());
    assert_eq!(recipe.manifest_digest, Some(digest));
}
