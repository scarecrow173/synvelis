//! TIM-04 (issue #128): offline plugin-state *evidence* recipe — the
//! additive per-processor API carried beside [`ExportRequest`] on the
//! evidence-aware entry points.
//!
//! `Strict` + non-exact-eligible, missing, duplicated, stale or
//! coverage-mismatched per-processor evidence refuses the export at
//! the preflight stage — before any staged destination exists.
//! Coverage is by processor identity against the rendered project's
//! routing truth, not the evidence's own claims: `Standard` passes
//! and records the recipe verbatim on the terminal receipt; degraded
//! quality is never upgraded to an exact claim. The legacy aggregate
//! [`PluginStateRecipe`] contract is untouched — see
//! `tim04_plugin_state.rs` for the frozen main-era surface.

use std::collections::BTreeSet;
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
    ClipExtent, ClipPlacement, ClipPlayback, Command, ContentDigest, CounterIdGenerator,
    DirectoryPluginStateStore, InMemoryPluginStateStore, LaneId, MediaDuration, MediaTimeValue,
    PLUGIN_STATE_SCHEMA_VERSION, PlaybackMapping, PluginStateBinding, PluginStateEvidence,
    PluginStateExternalDependencyEvidence, PluginStateFailureKind, PluginStateManifest,
    PluginStateOutcome, PluginStateQualitySummary, PluginStateReceipt, PluginStateRecord,
    PluginStateStore, Processor, ProcessorBinding, ProcessorId, Project, ProjectController,
    ProjectId, ProjectOp, ProjectRevision, SourceFrame, SourceId, SourceRange, StateCaptureQuality,
    StateQualityPolicy, TimeAnchor, plugin_state_manifest_name,
};
use synvelis_render::{
    EvidenceExportOutcome, EvidenceExportReceipt, ExportError, ExportJob, ExportRequest,
    ExportStage, OfflineRenderSupport, OutputHooks, PluginStateEvidenceRecipe,
    PluginStateProjectionError, PluginStateProjectionSource, PluginStateRecipe, PreflightError,
    RenderSnapshot, TailPolicy, export_with_host_and_plugin_state_evidence,
    export_with_plugin_state_evidence, preflight::preflight_static_with_plugin_state_evidence,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim04-ev-{name}-{}-{}",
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

/// The evidence-aware request always leaves the legacy
/// [`ExportRequest::plugin_state`] field `None` — the two quality
/// models never share one request.
fn request(destination: PathBuf) -> ExportRequest {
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
        plugin_state: None,
    }
}

fn recipe(
    policy: StateQualityPolicy,
    records: Vec<PluginStateEvidence>,
) -> PluginStateEvidenceRecipe {
    PluginStateEvidenceRecipe {
        policy,
        records,
        manifest_digest: Some(ContentDigest::sha256(b"manifest")),
        admission: None,
    }
}

fn failed(outcome: EvidenceExportOutcome) -> (ExportStage, ExportError) {
    match outcome {
        EvidenceExportOutcome::Failed { stage, error } => (stage, error),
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
// structured per-processor shape the recipe carries; `records` is the
// single authoritative payload and `summary()` derives from it.
// ------------------------------------------------------------------

fn captured(quality: StateCaptureQuality) -> PluginStateOutcome {
    PluginStateOutcome::Captured {
        quality,
        blob_digest: ContentDigest::sha256(STATE_BLOB),
        blob_len: STATE_BLOB.len() as u64,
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

/// A `GraphProcessor` pass-through reporting `Verified` offline
/// support — lets the host-provisioned export render resolved chain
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
// Preflight gate matrix — coverage is checked against the rendered
// project's routing truth, never against the evidence's own claims.
// ------------------------------------------------------------------

#[test]
fn strict_rejects_every_non_exact_class() {
    let root = scratch("gate");
    let c = controller_with_processors(2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    for entries in [
        // One BestEffort among exact records — never promoted.
        vec![
            manifest_record_at(&c, 0, captured(StateCaptureQuality::Coordinated)),
            manifest_record_at(&c, 1, captured(StateCaptureQuality::BestEffort)),
        ],
        // One Unsupported among exact records.
        vec![
            manifest_record_at(&c, 0, captured(StateCaptureQuality::Coordinated)),
            manifest_record_at(&c, 1, PluginStateOutcome::Unsupported),
        ],
        // One typed failure among exact records.
        vec![
            manifest_record_at(&c, 0, captured(StateCaptureQuality::Coordinated)),
            manifest_record_at(
                &c,
                1,
                PluginStateOutcome::Failed {
                    kind: PluginStateFailureKind::Crashed,
                },
            ),
        ],
    ] {
        let req = request(root.join("out.wav"));
        let evidence = admitted_recipe(&c, entries, StateQualityPolicy::Strict);
        let result = preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence));
        assert!(
            matches!(result, Err(PreflightError::PluginStateQuality { .. })),
            "expected PluginStateQuality, got {result:?}"
        );
    }
}

#[test]
fn strict_rejects_unadmitted_evidence() {
    let root = scratch("unadmitted");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Perfect records with a plausible digest but no store admission
    // — a struct literal — cannot mint verified exactness: the
    // manifest bytes and captured blobs were never read back and
    // verified, so Strict refuses before the record checks run.
    let literal = recipe(StateQualityPolicy::Strict, exact_records(&c));
    let req = request(root.join("literal.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&literal)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // `from_manifest` is the same caller-asserted pairing — the
    // digest is asserted, not verified against store bytes.
    let manifest = manifest_with(&c, exact_entries(&c));
    let digest = ContentDigest::sha256(&serde_json::to_vec(&manifest).unwrap());
    let asserted =
        PluginStateEvidenceRecipe::from_manifest(&manifest, digest, StateQualityPolicy::Strict);
    assert!(asserted.admission.is_none());
    let req = request(root.join("asserted.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&asserted)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // …while the same records admitted through the store pass —
    // admission and the record gate compose, neither replaces the
    // other.
    let admitted = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);
    let req = request(root.join("admitted.wav"));
    assert!(preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&admitted)).is_ok());
}

#[test]
fn strict_rejects_admission_transplanted_onto_other_records() {
    let root = scratch("transplant");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // The admission token is bound to the exact records/digest it
    // verified — mutating the recipe's evidence after admission
    // breaks the match and Strict refuses rather than trust the
    // stale proof.
    let mut tampered = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);
    tampered.records[0].stored_at = "forged".into();
    let req = request(root.join("tampered.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&tampered)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // Dropping the digest breaks the binding the same way.
    let mut no_digest = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);
    no_digest.manifest_digest = None;
    let req = request(root.join("nodigest.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&no_digest)),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_requires_exact_processor_coverage() {
    let root = scratch("coverage-gate");

    // Evidence naming a processor absent from the project refuses —
    // even when the record count happens to match nothing else.
    // Admission verifies store integrity only; project coverage stays
    // the preflight gate's job, so the foreign record is admitted and
    // then refused here.
    let c = controller();
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let wrong_project = admitted_recipe(
        &c,
        vec![foreign_record(ProcessorId::new(999), c.live_revision().0)],
        StateQualityPolicy::Strict,
    );
    let req = request(root.join("wrong.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&wrong_project)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // Full exact coverage passes.
    let c = controller_with_processors(2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let covered = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);
    let req = request(root.join("covered.wav"));
    assert!(preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&covered)).is_ok());

    // Missing one of two processors refuses — count alone is not
    // coverage evidence.
    let partial = admitted_recipe(
        &c,
        vec![manifest_record_at(
            &c,
            0,
            captured(StateCaptureQuality::Coordinated),
        )],
        StateQualityPolicy::Strict,
    );
    let req = request(root.join("partial.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&partial)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // Empty records can never vacuously pass a project that has
    // processors — every expected processor must be covered.
    let empty = admitted_recipe(&c, Vec::new(), StateQualityPolicy::Strict);
    let req = request(root.join("empty.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&empty)),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_records_for_absent_processors_on_empty_project() {
    let root = scratch("absent");

    // A project with no processors still rejects evidence that names
    // processors it does not have — records are checked against the
    // project's routing truth in both directions.
    let c = controller();
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let foreign = admitted_recipe(
        &c,
        vec![foreign_record(ProcessorId::new(1), c.live_revision().0)],
        StateQualityPolicy::Strict,
    );
    let req = request(root.join("foreign.wav"));
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&foreign)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // …while a plugin-free project with empty records is not
    // blanket-rejected: there is no processor state to prove.
    let empty = admitted_recipe(&c, Vec::new(), StateQualityPolicy::Strict);
    let req = request(root.join("empty.wav"));
    assert!(preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&empty)).is_ok());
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
    let mut entries = exact_entries(&c);
    entries[1].processor_id = ProcessorId::new(999_999);
    assert_ne!(entries[1].processor_id, ids[1]);
    let req = request(root.join("swap.wav"));
    let evidence = admitted_recipe(&c, entries, StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_stale_project_revision() {
    let root = scratch("revision");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Evidence captured at a different project revision cannot prove
    // it describes the rendered project — Strict refuses.
    let mut entries = exact_entries(&c);
    entries[0].project_revision = c.live_revision().0 + 1;
    let req = request(root.join("rev.wav"));
    let evidence = admitted_recipe(&c, entries, StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn strict_rejects_stale_or_missing_binding_identity() {
    let root = scratch("binding");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // A different plugin descriptor under the same processor is
    // stale evidence — Strict refuses rather than attach old state
    // to a rebound plugin.
    let mut stale_desc = exact_entries(&c);
    stale_desc[0].binding.as_mut().unwrap().descriptor = "other-plugin".into();
    let req = request(root.join("desc.wav"));
    let evidence = admitted_recipe(&c, stale_desc, StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // A different plugin version under the same processor is stale
    // evidence — Strict refuses rather than attach old state to a
    // rebound plugin.
    let mut stale = exact_entries(&c);
    stale[0].binding.as_mut().unwrap().version = "2.0".into();
    let req = request(root.join("stale.wav"));
    let evidence = admitted_recipe(&c, stale, StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // Same for a capability revision change.
    let mut stale_cap = exact_entries(&c);
    stale_cap[0].binding.as_mut().unwrap().capability_revision = 99;
    let req = request(root.join("cap.wav"));
    let evidence = admitted_recipe(&c, stale_cap, StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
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
    let mut entries = exact_entries(&c);
    entries[0].external_dependencies = PluginStateExternalDependencyEvidence::Unknown;
    let req = request(root.join("deps.wav"));
    let evidence = admitted_recipe(&c, entries, StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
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
    let record = PluginStateRecord {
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
        detail: None,
    };
    let req = request(root.join("unresolved.wav"));
    let evidence = admitted_recipe(&c, vec![record], StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
        Err(PreflightError::PluginStateQuality { .. })
    ));
}

#[test]
fn evidence_and_legacy_recipe_are_mutually_exclusive() {
    let root = scratch("ambiguous");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // One call carries exactly one plugin-state quality model:
    // combining the evidence recipe with the legacy aggregate recipe
    // is a preflight failure, never a merged claim.
    let mut req = request(root.join("ambiguous.wav"));
    req.plugin_state = Some(PluginStateRecipe {
        policy: StateQualityPolicy::Strict,
        evidence: PluginStateQualitySummary {
            processors: 1,
            exact: 1,
            degraded: 0,
            unsupported: 0,
            failed: 0,
        },
        manifest_digest: None,
    });
    let evidence = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);
    assert!(matches!(
        preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)),
        Err(PreflightError::PluginStateQuality { .. })
    ));

    // The legacy field alone still runs the untouched aggregate gate.
    let req = request(root.join("legacy-only.wav"));
    let evidence = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);
    assert!(preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&evidence)).is_ok());

    // And the evidence entry point refuses the same combination
    // end-to-end before any output byte exists.
    let mut req = request(root.join("ambiguous-e2e.wav"));
    req.plugin_state = Some(PluginStateRecipe {
        policy: StateQualityPolicy::Standard,
        evidence: PluginStateQualitySummary {
            processors: 0,
            exact: 0,
            degraded: 0,
            unsupported: 0,
            failed: 0,
        },
        manifest_digest: None,
    });
    let job = ExportJob::new();
    let outcome = export_with_plugin_state_evidence(
        &snapshot,
        &req,
        Some(admitted_recipe(
            &c,
            exact_entries(&c),
            StateQualityPolicy::Strict,
        )),
        OutputHooks::default(),
        &job,
    );
    let (stage, err) = failed(outcome);
    assert_eq!(stage, ExportStage::Preflight);
    assert!(matches!(
        err,
        ExportError::Preflight(PreflightError::PluginStateQuality { .. })
    ));
    assert!(!root.join("ambiguous-e2e.wav").exists());
}

#[test]
fn standard_passes_and_none_claims_nothing() {
    let root = scratch("standard-gate");
    let c = controller_with_processors(1);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // Standard never gates — degraded, foreign or malformed records
    // all reach the receipt verbatim.
    let degraded = recipe(
        StateQualityPolicy::Standard,
        vec![PluginStateEvidence {
            processor_id: ProcessorId::new(999),
            binding: None,
            project_revision: 0,
            stored_at: "test".into(),
            outcome: captured(StateCaptureQuality::BestEffort),
            external_dependencies: PluginStateExternalDependencyEvidence::Unknown,
        }],
    );
    let req = request(root.join("std.wav"));
    assert!(preflight_static_with_plugin_state_evidence(&snapshot, &req, Some(&degraded)).is_ok());

    // `None` makes no plugin-state claim — identical to the legacy
    // field's `None`.
    let req = request(root.join("none.wav"));
    assert!(preflight_static_with_plugin_state_evidence(&snapshot, &req, None).is_ok());
}

// ------------------------------------------------------------------
// Recipe constructors — the summary is always derived from records.
// ------------------------------------------------------------------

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
    // A save receipt is caller-asserted evidence — no store read
    // verified these records, so no admission proof is attached and
    // Strict preflight would refuse it.
    assert!(recipe.admission.is_none());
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

// ------------------------------------------------------------------
// End-to-end: the gate fires before any output byte exists; Standard
// records the recipe verbatim on the evidence-aware receipt.
// ------------------------------------------------------------------

#[test]
fn strict_export_fails_at_preflight_before_destination() {
    let root = scratch("e2e-strict");
    let (c, _src) = fixture_with_processors(&root, 2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // One BestEffort record among otherwise exact evidence — admitted
    // through the store, then refused by the Strict record gate.
    let mut entries = exact_entries(&c);
    entries[1].outcome = captured(StateCaptureQuality::BestEffort);
    let dest = root.join("strict.wav");
    let req = request(dest.clone());
    let evidence = admitted_recipe(&c, entries, StateQualityPolicy::Strict);
    let job = ExportJob::new();
    let outcome = export_with_plugin_state_evidence(
        &snapshot,
        &req,
        Some(evidence),
        OutputHooks::default(),
        &job,
    );
    let (stage, err) = failed(outcome);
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
    let req = request(dest.clone());
    let evidence = recipe(StateQualityPolicy::Standard, records);
    let job = ExportJob::new();
    let outcome = export_with_plugin_state_evidence(
        &snapshot,
        &req,
        Some(evidence),
        OutputHooks::default(),
        &job,
    );
    let EvidenceExportOutcome::Completed { receipt } = outcome else {
        panic!("expected Completed, got {outcome:?}");
    };
    let recorded = completed_receipt(&receipt);
    assert_eq!(recorded.policy, StateQualityPolicy::Standard);
    assert_eq!(recorded.records.len(), 2);
    let summary = recorded.summary();
    assert_eq!(summary.processors, 2);
    assert_eq!(summary.exact, 1);
    assert_eq!(summary.degraded, 1);
    // The degraded record stays degraded — never an exact claim.
    assert!(!summary.exact_eligible());
    // Unadmitted caller-asserted evidence stays marked as such on the
    // receipt — Standard records it verbatim without upgrading it.
    assert!(recorded.admission.is_none());
    // The legacy view inside the same receipt carries no aggregate
    // recipe — the two quality models never coexist.
    assert!(receipt.export.plugin_state.is_none());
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
    let req = request(dest.clone());
    let evidence = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);
    let job = ExportJob::new();
    let outcome = export_with_host_and_plugin_state_evidence(
        &snapshot,
        &req,
        Some(evidence),
        &[],
        OutputHooks::default(),
        &job,
        &mut host,
    );
    assert!(outcome.is_completed(), "got {outcome:?}");
    let EvidenceExportOutcome::Completed { receipt } = outcome else {
        unreachable!()
    };
    let recorded = completed_receipt(&receipt);
    assert_eq!(recorded.records.len(), 2);
    assert!(recorded.summary().exact_eligible());
    // The receipt carries the admission proof verbatim — the evidence
    // that passed Strict is provably the store-verified one.
    let admission = recorded.admission.as_ref().expect("admission proof");
    assert_eq!(admission.source(), PluginStateProjectionSource::StoreHead);
    assert_eq!(admission.verified_blob_digests().len(), 1);
    assert!(dest.exists());
}

#[test]
fn evidence_entry_point_without_recipe_matches_legacy_behavior() {
    let root = scratch("e2e-none");
    let (c, _src) = basic_fixture(&root);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));

    // `None` makes no plugin-state claim — the evidence-aware entry
    // point completes exactly like the legacy `export`.
    let dest = root.join("none.wav");
    let req = request(dest.clone());
    let job = ExportJob::new();
    let outcome =
        export_with_plugin_state_evidence(&snapshot, &req, None, OutputHooks::default(), &job);
    assert!(outcome.is_completed(), "got {outcome:?}");
    let EvidenceExportOutcome::Completed { receipt } = outcome else {
        unreachable!()
    };
    assert!(receipt.plugin_state.is_none());
    assert!(receipt.export.plugin_state.is_none());
    assert!(receipt.export.verified.reopened);
    assert!(dest.exists());
}

/// Unwraps the evidence recipe off a completed receipt — every
/// evidence-path completion carries the caller's recipe verbatim.
fn completed_receipt(receipt: &EvidenceExportReceipt) -> &PluginStateEvidenceRecipe {
    receipt
        .plugin_state
        .as_ref()
        .expect("evidence recipe on receipt")
}

// ------------------------------------------------------------------
// Evidence Admission Boundary — `from_store_head` / `from_store_manifest`
// are the only constructors that read the manifest through a
// `PluginStateStore` and verify the name↔digest↔bytes↔records chain
// plus every captured blob before admitting evidence. They return the
// only recipe shape `Strict` accepts; `from_save_receipt`,
// `from_manifest` and struct literals stay caller-asserted
// (`admission: None`) and can never mint verified exactness. These
// tests pin the admission contract, not the already-covered Strict
// gate properties.
// ------------------------------------------------------------------

/// Shared captured-blob payload — `captured()` digests exactly these
/// bytes, so every `Captured` outcome in the fixtures resolves to one
/// store blob.
const STATE_BLOB: &[u8] = b"plugin-state";

/// One manifest [`PluginStateRecord`] mirroring [`record_at`] — the
/// same identity/revision/binding, plus the persisted `detail` slot.
fn manifest_record_at(
    c: &ProjectController,
    index: usize,
    outcome: PluginStateOutcome,
) -> PluginStateRecord {
    let evidence = record_at(c, index, outcome);
    PluginStateRecord {
        processor_id: evidence.processor_id,
        binding: evidence.binding,
        project_revision: evidence.project_revision,
        stored_at: evidence.stored_at,
        outcome: evidence.outcome,
        external_dependencies: evidence.external_dependencies,
        detail: None,
    }
}

/// A schema-v1 manifest carrying `entries` for `c`.
fn manifest_with(c: &ProjectController, entries: Vec<PluginStateRecord>) -> PluginStateManifest {
    PluginStateManifest {
        schema_version: PLUGIN_STATE_SCHEMA_VERSION,
        project_id: c.live().project_id,
        project_revision: c.live_revision().0,
        project_head: None,
        ordering_key: None,
        entries,
    }
}

/// Serialized manifest bytes — what a store read returns.
fn manifest_bytes(c: &ProjectController, entries: Vec<PluginStateRecord>) -> Vec<u8> {
    serde_json::to_vec(&manifest_with(c, entries)).unwrap()
}

/// Exact-eligible manifest entries — one per live processor, each
/// `Captured` at `Coordinated` quality over the shared blob.
fn exact_entries(c: &ProjectController) -> Vec<PluginStateRecord> {
    (0..c.live().routing.processors.len())
        .map(|index| manifest_record_at(c, index, captured(StateCaptureQuality::Coordinated)))
        .collect()
}

/// A manifest entry for a processor the project does not have —
/// admission verifies store integrity only; project coverage stays
/// the preflight gate's job.
fn foreign_record(processor_id: ProcessorId, project_revision: u64) -> PluginStateRecord {
    PluginStateRecord {
        processor_id,
        binding: Some(PluginStateBinding {
            descriptor: "foreign-plugin".into(),
            version: "1.0".into(),
            capability_revision: 1,
            host_runtime_instance: "test-host".into(),
            graph_generation: 1,
        }),
        project_revision,
        stored_at: "test".into(),
        outcome: captured(StateCaptureQuality::Coordinated),
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
        detail: None,
    }
}

/// Publishes the shared state blob plus a manifest built from
/// `entries` into a fresh store — HEAD points at the manifest.
fn store_with_entries(
    c: &ProjectController,
    entries: Vec<PluginStateRecord>,
) -> (InMemoryPluginStateStore, String) {
    let mut store = InMemoryPluginStateStore::new();
    let digest = ContentDigest::sha256(STATE_BLOB);
    store.put_blob(&digest, STATE_BLOB).unwrap();
    let name = store.save_manifest(&manifest_bytes(c, entries)).unwrap();
    (store, name)
}

/// Admits `entries` through the store HEAD and returns the verified
/// recipe — the only evidence shape `Strict` accepts.
fn admitted_recipe(
    c: &ProjectController,
    entries: Vec<PluginStateRecord>,
    policy: StateQualityPolicy,
) -> PluginStateEvidenceRecipe {
    let (store, _name) = store_with_entries(c, entries);
    PluginStateEvidenceRecipe::from_store_head(&store, policy).expect("store-admitted evidence")
}

#[test]
fn admission_binds_records_digest_name_and_blobs() {
    let root = scratch("admit-ok");
    let (c, _src) = fixture_with_processors(&root, 2);
    let (store, name) = store_with_entries(&c, exact_entries(&c));
    let bytes = store.read_manifest(&name).unwrap();

    let admitted =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect("store-admitted evidence");
    assert_eq!(
        admitted.manifest_digest,
        Some(ContentDigest::sha256(&bytes))
    );
    assert_eq!(admitted.records.len(), 2);
    // Records are the manifest's own `evidences()` projection —
    // produced from the verified bytes, not caller-asserted.
    let manifest: PluginStateManifest = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(admitted.records, manifest.evidences());
    assert!(admitted.summary().exact_eligible());

    // The admission proof names the store object it verified and the
    // blobs it read back — `verified_blob_digests` is the set of
    // captured blobs proven present and intact at admission.
    let admission = admitted.admission.as_ref().expect("admission proof");
    assert_eq!(admission.manifest_name(), name);
    assert_eq!(admission.manifest_digest(), ContentDigest::sha256(&bytes));
    assert_eq!(
        admission.source(),
        PluginStateProjectionSource::ExplicitManifest
    );
    assert_eq!(
        admission.verified_blob_digests(),
        &BTreeSet::from([ContentDigest::sha256(STATE_BLOB)])
    );
}

#[test]
fn admission_reads_store_head_and_rejects_unknown_names() {
    let root = scratch("admit-head");
    let (c, _src) = fixture_with_processors(&root, 1);

    // An empty store has no HEAD manifest to admit.
    let empty = InMemoryPluginStateStore::new();
    assert!(matches!(
        PluginStateEvidenceRecipe::from_store_head(&empty, StateQualityPolicy::Strict),
        Err(PluginStateProjectionError::NoHeadManifest)
    ));

    let (store, name) = store_with_entries(&c, exact_entries(&c));
    // `save_manifest` pointed HEAD at the manifest — the head path
    // admits the same verified evidence as the explicit name.
    let via_head = PluginStateEvidenceRecipe::from_store_head(&store, StateQualityPolicy::Strict)
        .expect("HEAD-admitted evidence");
    assert_eq!(
        via_head
            .admission
            .as_ref()
            .expect("admission proof")
            .source(),
        PluginStateProjectionSource::StoreHead
    );
    let via_name =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect("name-admitted evidence");
    assert_eq!(via_head.manifest_digest, via_name.manifest_digest);
    assert_eq!(via_head.records, via_name.records);

    // Names outside the content-addressed syntax and well-formed
    // names absent from the store both fail closed.
    assert!(matches!(
        PluginStateEvidenceRecipe::from_store_manifest(
            &store,
            "not-a-manifest-name",
            StateQualityPolicy::Strict
        ),
        Err(PluginStateProjectionError::InvalidManifestName { .. })
    ));
    let missing = plugin_state_manifest_name(b"absent manifest bytes");
    assert!(matches!(
        PluginStateEvidenceRecipe::from_store_manifest(
            &store,
            &missing,
            StateQualityPolicy::Strict
        ),
        Err(PluginStateProjectionError::ManifestRead { .. })
    ));
}

#[test]
fn admission_rejects_name_that_is_not_content_derived() {
    let root = scratch("admit-name");
    let (c, _src) = fixture_with_processors(&root, 1);
    let store_root = root.join("store");
    let store = DirectoryPluginStateStore::create(&store_root).unwrap();
    let bytes = manifest_bytes(&c, exact_entries(&c));

    // Plant the manifest bytes under a name derived from OTHER bytes:
    // the store hands back bytes whose content-derived name differs,
    // so admission cannot prove this object is what the name claims.
    let foreign_name = plugin_state_manifest_name(b"other manifest bytes");
    fs::write(store_root.join("manifests").join(&foreign_name), &bytes).unwrap();
    let err = PluginStateEvidenceRecipe::from_store_manifest(
        &store,
        &foreign_name,
        StateQualityPolicy::Strict,
    )
    .expect_err("misnamed manifest bytes must fail closed");
    assert!(matches!(
        err,
        PluginStateProjectionError::ManifestDigestMismatch { .. }
    ));
}

#[test]
fn admission_rejects_malformed_and_unsupported_schema() {
    let mut store = InMemoryPluginStateStore::new();
    // Garbage bytes publish under their own content-derived name; the
    // read-back fails manifest parsing.
    let bad_name = store.save_manifest(b"not json").unwrap();
    let err = PluginStateEvidenceRecipe::from_store_manifest(
        &store,
        &bad_name,
        StateQualityPolicy::Strict,
    )
    .expect_err("malformed manifest must fail closed");
    assert!(matches!(
        err,
        PluginStateProjectionError::MalformedManifest { .. }
    ));

    // A schema-v2 manifest parses but sits outside the supported
    // ladder — admission refuses rather than guessing.
    let root = scratch("admit-schema");
    let (c, _src) = fixture_with_processors(&root, 1);
    let mut manifest = manifest_with(&c, exact_entries(&c));
    manifest.schema_version = PLUGIN_STATE_SCHEMA_VERSION + 1;
    let name = store
        .save_manifest(&serde_json::to_vec(&manifest).unwrap())
        .unwrap();
    let err =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect_err("unsupported schema must fail closed");
    assert!(matches!(
        err,
        PluginStateProjectionError::UnsupportedSchema { .. }
    ));
}

#[test]
fn admission_rejects_duplicate_processor_records() {
    let root = scratch("admit-dup");
    let (c, _src) = fixture_with_processors(&root, 2);
    let mut entries = exact_entries(&c);
    entries.push(entries[0].clone());
    let (store, name) = store_with_entries(&c, entries);
    let err =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect_err("duplicate processor records must fail closed");
    assert!(matches!(
        err,
        PluginStateProjectionError::DuplicateProcessor { .. }
    ));
}

#[test]
fn admission_rejects_missing_and_corrupt_blobs() {
    let root = scratch("admit-blob");
    let (c, _src) = fixture_with_processors(&root, 1);

    // The manifest publishes cleanly but its captured blob was never
    // stored — structurally valid evidence referencing a missing blob
    // cannot be admitted, so it can never reach a Strict pass.
    let mut store = InMemoryPluginStateStore::new();
    let name = store
        .save_manifest(&manifest_bytes(&c, exact_entries(&c)))
        .unwrap();
    let err =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect_err("missing blob must fail closed");
    assert!(matches!(
        err,
        PluginStateProjectionError::MissingBlob { .. }
    ));

    // Bytes stored under the recorded digest that do not hash to it —
    // the blob exists but is corrupt.
    let mut store = InMemoryPluginStateStore::new();
    let digest = ContentDigest::sha256(STATE_BLOB);
    store.put_blob(&digest, b"tampered plugin state").unwrap();
    let name = store
        .save_manifest(&manifest_bytes(&c, exact_entries(&c)))
        .unwrap();
    let err =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect_err("corrupt blob must fail closed");
    assert!(matches!(
        err,
        PluginStateProjectionError::CorruptBlob { .. }
    ));
}

#[test]
fn admission_rejects_capture_without_binding() {
    let root = scratch("admit-binding");
    let (c, _src) = fixture_with_processors(&root, 1);
    let mut entries = exact_entries(&c);
    // A Captured record without capture-time binding identity cannot
    // prove it is not stale — the same rule the RCP-01 projection
    // enforces.
    entries[0].binding = None;
    let (store, name) = store_with_entries(&c, entries);
    let err =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect_err("binding-less capture must fail closed");
    assert!(matches!(
        err,
        PluginStateProjectionError::MissingCaptureBinding { .. }
    ));
}

#[test]
fn admission_accepts_blobless_outcomes_without_blobs() {
    let root = scratch("admit-blobless");
    let (c, _src) = fixture_with_processors(&root, 1);
    // `Unsupported`/`Failed` outcomes carry no blob by construction —
    // a manifest of them admits with no blobs in the store at all.
    let entries = vec![manifest_record_at(&c, 0, PluginStateOutcome::Unsupported)];
    let mut store = InMemoryPluginStateStore::new();
    let name = store.save_manifest(&manifest_bytes(&c, entries)).unwrap();
    let admitted =
        PluginStateEvidenceRecipe::from_store_manifest(&store, &name, StateQualityPolicy::Strict)
            .expect("blob-less outcome needs no blob");
    let admission = admitted.admission.as_ref().expect("admission proof");
    assert!(admission.verified_blob_digests().is_empty());
}

#[test]
fn admitted_evidence_passes_strict_preflight() {
    let root = scratch("admit-e2e");
    let (c, _src) = fixture_with_processors(&root, 2);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let evidence = admitted_recipe(&c, exact_entries(&c), StateQualityPolicy::Strict);

    // The admitted recipe is store-verified evidence the Strict gate
    // accepts — admission and preflight compose, neither replaces
    // the other.
    preflight_static_with_plugin_state_evidence(
        &snapshot,
        &request(root.join("out.wav")),
        Some(&evidence),
    )
    .expect("admitted exact evidence passes Strict preflight");
}
