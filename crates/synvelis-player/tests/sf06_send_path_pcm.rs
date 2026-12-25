//! SF-06 cross-gate headless fixtures (Issue #109): PCM-level oracles
//! for the send/bus path that the SF-01..05 slice tests verified only
//! at the lowering/source-map layer.
//!
//! - `sf06_send_pcm_pre_vs_post_tap` — a `PreFader` send carries the
//!   post-chain/pre-fader strip signal while a `PostFader` send
//!   carries the fader output; with the strip fader at 0.5 the two
//!   taps are measurably different at the master output, and the
//!   rendered PCM matches the independently derived sum exactly.
//! - `sf06_graph_edit_pcm_undo_save_reload` — a `RoutingEditIntent`
//!   commits bus+send+return wiring as one revision/one undo; master
//!   PCM matches the analytic golden before and after the edit, a
//!   save→load round-trip preserves project and PCM, and a single
//!   undo restores the pre-edit PCM bit-for-bit.
//! - `sf06_mute_solo_pcm_through_sends` — muting a strip silences its
//!   main *and* send contributions at the master (measured zeros,
//!   not unobserved), and soloing one strip removes every other
//!   strip's main+send contribution while the soloed strip still
//!   sounds through both paths.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use synvelis_player::driver::PumpPolicy;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::lowering::EngineConfig;
use synvelis_player::resolver::prepare;
use synvelis_player::routing_engine::{RoutingDeps, RoutingEngine};
use synvelis_player::{ImportOutcome, PlayReport};
use synvelis_project::apply::ApplyApproval;
use synvelis_project::snapshot::{SnapshotCancel, SnapshotResolver};
use synvelis_project::variant::{
    AdoptIntent, AdoptOutcome, AdoptSources, BranchEditOp, BranchEditOpIntent,
    DirectoryBranchContentStore, NoopRuntimePublish, RuntimePublishState, StripDomainMask,
    StripField, StripFieldsAdapter, VariantScope, adopt_branch_adapted, edit_branch_op,
    fork_variant_set, scope_digest,
};
use synvelis_project::{
    BuildBudget, BuildMode, BusKind, BusRef, ClipExtent, ClipPlacement, ClipPlayback, Command,
    ConnectionKind, ConnectionRef, ControlOwner, CounterIdGenerator, ExplicitChannelMap,
    ExplicitConversionPolicy, InMemoryStore, MediaDuration, MediaTimeValue, ParameterRole,
    PlaybackMapping, PortDirection, PortRef, Project, ProjectController, ProjectId, ProjectOp,
    ProjectRevision, ProjectStore, RoutingBuildRequestId, RoutingCompileRequest, RoutingEdit,
    RoutingEditIntent, RuntimeClockEpochRef, RuntimeInstanceId, SendGainSpec, SendTap, SourceFrame,
    SourceId, SourceRange, StripId, StripRef, TempBusId, TempConnectionId, TempSendId, TimeAnchor,
    port_capability_generation, routing_fingerprint,
};

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_media_reader::PrefetchConfig;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

const CLIP_FRAMES: usize = 480;

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-sf06pcm-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0x109), "sf06"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap()
}

fn media_placement(start_frame: u64, end_frame: u64, rate: u32) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Absolute(
            MediaTimeValue::new(i64::try_from(start_frame).unwrap(), 1, rate).unwrap(),
        ),
        extent: ClipExtent::Absolute(
            MediaDuration::new(i64::try_from(end_frame - start_frame).unwrap(), 1, rate).unwrap(),
        ),
    }
}

fn natural_playback(offset: i64, frames: i64) -> ClipPlayback {
    ClipPlayback {
        source_region: SourceRange::try_new(
            SourceFrame::new(offset).unwrap(),
            SourceFrame::new(offset + frames).unwrap(),
        )
        .unwrap(),
        mapping: PlaybackMapping::Natural,
    }
}

fn engine() -> EngineConfig {
    EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 256,
    }
}

fn canonical_format() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(48_000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn prefetch() -> PrefetchConfig {
    PrefetchConfig {
        block_frames: 256,
        block_count: 8,
        channels: 2,
        sample_rate: 48_000,
    }
}

fn request(id: u64, revision: ProjectRevision) -> RoutingCompileRequest {
    RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: revision,
        mode: BuildMode::Realtime,
        resource_budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    }
}

fn new_engine() -> RoutingEngine {
    RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1))
}

/// Imports a stereo fixture and returns the commit outcome.
fn import_stereo(
    c: &mut ProjectController,
    root: &Path,
    name: &str,
    frames: usize,
) -> ImportOutcome {
    let wav = root.join(name);
    write_fixture(&wav, 2, 48_000, frames).unwrap();
    import_local(
        c,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
}

/// Adds a track, gives it a strip (auto-wired to master), adds a lane
/// and returns (track, lane).
fn add_track_strip(
    c: &mut ProjectController,
) -> (synvelis_project::TrackId, synvelis_project::LaneId) {
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    apply(c, ProjectOp::AddLane { track_id: track });
    let lane = *c.live().tracks[&track].lane_ids.last().unwrap();
    (track, lane)
}

fn add_clip(
    c: &mut ProjectController,
    lane: synvelis_project::LaneId,
    source: SourceId,
    start: u64,
    end: u64,
    offset: i64,
) -> synvelis_project::ClipId {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: media_placement(start, end, 48_000),
            playback: natural_playback(offset, i64::try_from(end - start).unwrap()),
        },
    );
    *c.live().clips.keys().next_back().unwrap()
}

fn strip_of_track(project: &Project, track: synvelis_project::TrackId) -> StripId {
    project.routing.strip_of_track(track).map(|s| s.id).unwrap()
}

fn master_strip(project: &Project) -> StripId {
    project.routing.buses[&project.routing.master].strip
}

/// The strip's seeded `Fader` parameter target — the persisted base
/// the lowering bakes into the strip's post-fader gain.
fn strip_fader_target(
    c: &ProjectController,
    strip: StripId,
) -> synvelis_project::ParameterTargetId {
    *c.live()
        .control
        .targets
        .keys()
        .find(|id| {
            let t = &c.live().control.targets[*id];
            t.owner == ControlOwner::Strip(strip) && t.role == ParameterRole::Fader
        })
        .unwrap()
}

// ------------------------------------------------------------- intents

fn intent(c: &ProjectController, edits: Vec<RoutingEdit>) -> RoutingEditIntent {
    RoutingEditIntent {
        operation_id: "sf06".into(),
        expected_port_capability_generation: port_capability_generation(c.live()),
        edits,
        approved_conversion: ExplicitConversionPolicy::None,
    }
}

fn apply_intent(c: &mut ProjectController, edits: Vec<RoutingEdit>) -> ProjectRevision {
    apply(
        c,
        ProjectOp::Routing {
            intent: intent(c, edits),
        },
    )
}

fn strip_main(strip: StripId, direction: PortDirection) -> PortRef {
    PortRef::StripMain {
        strip: StripRef::Existing(strip),
        direction,
    }
}

fn bus_main(bus: BusRef, direction: PortDirection) -> PortRef {
    PortRef::StripMain {
        strip: StripRef::OfBus(bus),
        direction,
    }
}

/// `CreateBus` + bus→master `Main` connection + one `CreateSend`
/// per `(strip, tap, gain)` — the whole send/return wiring commits
/// as a single revision inside one intent.
fn wire_sends(
    c: &mut ProjectController,
    master: StripId,
    sends: &[(StripId, SendTap, f64)],
) -> ProjectRevision {
    let temp_bus = TempBusId(1);
    let mut edits = vec![
        RoutingEdit::CreateBus {
            temp_id: temp_bus,
            kind: BusKind::Return,
            name: "verb".into(),
        },
        RoutingEdit::CreateConnection {
            temp_id: TempConnectionId(1),
            source: bus_main(BusRef::Temp(temp_bus), PortDirection::Output),
            destination: strip_main(master, PortDirection::Input),
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    ];
    for (i, (strip, tap, gain)) in sends.iter().enumerate() {
        edits.push(RoutingEdit::CreateSend {
            temp_id: TempSendId(u32::try_from(i + 1).unwrap()),
            temp_connection: TempConnectionId(u32::try_from(i + 2).unwrap()),
            source: strip_main(*strip, PortDirection::Output),
            destination: bus_main(BusRef::Temp(temp_bus), PortDirection::Input),
            tap: *tap,
            level: SendGainSpec::Create {
                name: format!("send{i}"),
                initial: *gain,
            },
            channel_map: None,
        });
    }
    apply_intent(c, edits)
}

// ------------------------------------------------------------- render

/// Fresh-engine prepare→publish→run — every render is an independent
/// `Configured→Prepared→Published→Active` cycle so PCM comparisons
/// never carry engine state across revisions.
fn render(c: &mut ProjectController, media: &Path, request_id: u64, blocks: usize) -> PlayReport {
    let mut eng = new_engine();
    let revision = c.live_revision();
    let canonical = |_: SourceId| Some(canonical_format());
    let deps = RoutingDeps {
        canonical_of: &canonical,
        clips: c
            .live()
            .clips
            .values()
            .map(|clip| prepare(c.live(), clip.source_id, media, &prefetch()).unwrap())
            .collect(),
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    };
    let prepared = eng
        .prepare(&request(request_id, revision), c.live(), revision, deps)
        .unwrap()
        .expect_built();
    eng.publish(prepared, c.live(), revision).unwrap();
    eng.run(blocks, PumpPolicy::Every(1)).unwrap()
}

/// The clip used by every fixture: engine frames `[0, CLIP_FRAMES)`
/// carry `fixture_sample_f32(ch, f)`; everything after is silence.
fn clip_source_frame(engine_frame: usize) -> Option<usize> {
    (engine_frame < CLIP_FRAMES).then_some(engine_frame)
}

/// Asserts every rendered sample equals `gain ·` the fixture sample
/// inside the clip window and exact `0.0` outside it. All gains used
/// here are dyadic, so the expectation is bit-exact.
fn assert_golden(pcm: &[Vec<f32>], gain: f32, label: &str) {
    for (ch, plane) in pcm.iter().enumerate() {
        for (f, s) in plane.iter().enumerate() {
            let expected =
                clip_source_frame(f).map_or(0.0, |src| fixture_sample_f32(ch, src) * gain);
            assert_eq!(*s, expected, "{label}: ch{ch} frame{f}");
        }
    }
}

/// Two-clip variant: clip A covers engine `[0, CLIP_FRAMES)` reading
/// source `[0, CLIP_FRAMES)`; clip B covers `[CLIP_FRAMES, 2·CLIP)`
/// reading the same source range — `src` is the source frame.
fn assert_two_clip_golden(pcm: &[Vec<f32>], gain_a: f32, gain_b: f32, label: &str) {
    // An inaudible path is digital silence, not a signed product with zero gain.
    let scaled = |value: f32, gain: f32| if gain == 0.0 { 0.0 } else { value * gain };
    assert_eq!(pcm.len(), 2, "{label}: expected stereo");
    for (ch, plane) in pcm.iter().enumerate() {
        assert_eq!(
            plane.len(),
            4 * engine().block_frames,
            "{label}: ch{ch} length"
        );
        for (f, s) in plane.iter().enumerate() {
            let expected = if f < CLIP_FRAMES {
                scaled(fixture_sample_f32(ch, f), gain_a)
            } else if f < 2 * CLIP_FRAMES {
                scaled(fixture_sample_f32(ch, f - CLIP_FRAMES), gain_b)
            } else {
                0.0
            };
            assert_eq!(s.to_bits(), expected.to_bits(), "{label}: ch{ch} frame{f}");
        }
    }
}

// ---------------------------------------------------------------- tests

/// SF-ACT-02 / SF-VALID-03/04: pre- vs post-fader send taps carry
/// different signals once the fader is not unity, the send gain
/// stages apply their persisted levels, and the bus→master `Main`
/// edge sums everything at the master — all bit-exact against the
/// analytic oracle.
///
/// Topology: track clip → strip fader 0.5 → master (0.5·x);
/// pre-fader send 0.5 → return bus (1.0·x·0.5 = 0.5·x);
/// post-fader send 0.25 → return bus (0.5·x·0.25 = 0.125·x);
/// bus → master. Master = 0.5x + 0.5x + 0.125x = 1.125·x.
/// If the pre tap wrongly carried the post-fader signal the total
/// would be 0.875·x — the oracle discriminates the tap points.
#[test]
fn sf06_send_pcm_pre_vs_post_tap() {
    let root = scratch("tap");
    let mut c = controller();
    let out = import_stereo(&mut c, &root, "a.wav", 4_800);
    let (track, lane) = add_track_strip(&mut c);
    add_clip(
        &mut c,
        lane,
        out.commit.source_id,
        0,
        u64::try_from(CLIP_FRAMES).unwrap(),
        0,
    );
    let strip = strip_of_track(c.live(), track);
    let fader = strip_fader_target(&c, strip);
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );

    let master = master_strip(c.live());
    wire_sends(
        &mut c,
        master,
        &[
            (strip, SendTap::PreFader, 0.5),
            (strip, SendTap::PostFader, 0.25),
        ],
    );

    // 3 blocks = 768 frames: the 480-frame clip window plus tail
    // silence.
    let report = render(&mut c, &root.join("media"), 1, 3);
    assert_golden(&report.pcm, 1.125, "pre/post send taps");
}

/// SF-MODEL / SF-ACT-02: a routing edit's PCM is the authoritative
/// projection of the committed project — identical before/after a
/// save→load round-trip, and a single undo restores the pre-edit
/// PCM bit-for-bit.
///
/// Topology before the edit: track clip → master at fader 1.0
/// (PCM = x). The intent adds a return bus wired to master plus a
/// pre-fader send at 0.5 and a post-fader send at 0.25 — with unity
/// fader both taps carry x, so master = x + 0.5x + 0.25x = 1.75·x.
#[test]
fn sf06_graph_edit_pcm_undo_save_reload() {
    let root = scratch("edit");
    let mut c = controller();
    let out = import_stereo(&mut c, &root, "a.wav", 4_800);
    let (track, lane) = add_track_strip(&mut c);
    add_clip(
        &mut c,
        lane,
        out.commit.source_id,
        0,
        u64::try_from(CLIP_FRAMES).unwrap(),
        0,
    );
    let strip = strip_of_track(c.live(), track);
    let media = root.join("media");

    let before = render(&mut c, &media, 1, 3);
    assert_golden(&before.pcm, 1.0, "pre-edit");

    let rev_before = c.live_revision();
    let master = master_strip(c.live());
    wire_sends(
        &mut c,
        master,
        &[
            (strip, SendTap::PreFader, 0.5),
            (strip, SendTap::PostFader, 0.25),
        ],
    );
    // The whole gesture is exactly one revision.
    assert_eq!(c.live_revision().0, rev_before.0 + 1);

    let after = render(&mut c, &media, 2, 3);
    assert_golden(&after.pcm, 1.75, "post-edit");

    // Save → load: the reloaded project is identical and renders the
    // same PCM — the persisted state is the PCM authority.
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    let mut c2 = controller();
    c2.load(&store).unwrap();
    assert_eq!(c.live(), c2.live());
    let reloaded = render(&mut c2, &media, 3, 3);
    assert_eq!(reloaded.pcm, after.pcm);
    assert_eq!(reloaded.crc, after.crc);

    // One undo restores the pre-edit project *and* its PCM.
    c.undo().unwrap();
    let undone = render(&mut c, &media, 4, 3);
    assert_eq!(undone.pcm, before.pcm);
    assert_eq!(undone.crc, before.crc);
}

/// Two non-overlapping clips on distinct strips. Each sends half of
/// its post-fader signal to the same return bus, which feeds master.
fn two_clip_send_fixture(c: &mut ProjectController, root: &Path) -> (StripId, StripId) {
    let frames = u64::try_from(CLIP_FRAMES).unwrap();
    let a = import_stereo(c, root, "a.wav", 4_800);
    let b = import_stereo(c, root, "b.wav", 4_800);
    let (track_a, lane_a) = add_track_strip(c);
    add_clip(c, lane_a, a.commit.source_id, 0, frames, 0);
    let (track_b, lane_b) = add_track_strip(c);
    add_clip(c, lane_b, b.commit.source_id, frames, 2 * frames, 0);
    let strip_a = strip_of_track(c.live(), track_a);
    let strip_b = strip_of_track(c.live(), track_b);
    let master = master_strip(c.live());
    wire_sends(
        c,
        master,
        &[
            (strip_a, SendTap::PostFader, 0.5),
            (strip_b, SendTap::PostFader, 0.5),
        ],
    );
    (strip_a, strip_b)
}

/// Build an actual version-24 envelope with the unmarked legacy behavior;
/// changing only the in-memory enum would not exercise migration.
fn legacy_v24_store(c: &ProjectController, stored: &InMemoryStore) -> InMemoryStore {
    let head = stored.head().unwrap().unwrap();
    let mut env: serde_json::Value =
        serde_json::from_slice(&stored.read_snapshot(&head).unwrap()).unwrap();
    assert_eq!(env["project"]["routing"]["solo_policy"], "in-place-paths");
    env["project"]["routing"]
        .as_object_mut()
        .unwrap()
        .remove("solo_policy")
        .unwrap();
    env["schema_version"] = serde_json::json!(24);
    let mut old = InMemoryStore::new();
    old.save("mix", c.live_revision(), &serde_json::to_vec(&env).unwrap())
        .unwrap();
    old
}

fn assert_v24_solo_compatibility(c: &ProjectController, stored: &InMemoryStore, media: &Path) {
    use synvelis_project::routing::SoloRoutingPolicy;
    let mut old = legacy_v24_store(c, stored);
    let mut legacy = controller();
    legacy.load(&old).unwrap();
    assert_eq!(
        legacy.live().routing.solo_policy,
        SoloRoutingPolicy::LegacyStripSet
    );
    assert_ne!(
        routing_fingerprint(legacy.live()),
        routing_fingerprint(c.live())
    );
    let original = render(&mut legacy, media, 5, 4);
    assert_two_clip_golden(&original.pcm, 1.0, 1.0, "v24: old dry mix remains audible");
    legacy.save(&mut old).unwrap();
    let saved_head = old.head().unwrap().unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&old.read_snapshot(&saved_head).unwrap()).unwrap();
    assert!(saved["project"]["routing"].get("solo_policy").is_none());
    let mut reopened = controller();
    reopened.load(&old).unwrap();
    assert_eq!(render(&mut reopened, media, 6, 4).pcm, original.pcm);
}

/// Compare every stereo PCM sample of two independently identifiable
/// source windows, through actual Player graphs (not calculated strip flags).
#[test]
fn sf06_solo_in_place_routes_wet_and_dry_separately_and_preserves_legacy_pcm() {
    use synvelis_project::routing::SoloRoutingPolicy;
    let root = scratch("solo-path-compat");
    let mut c = controller();
    let (_, b) = two_clip_send_fixture(&mut c, &root);
    let media = root.join("media");
    let ret = c
        .live()
        .routing
        .buses
        .values()
        .find(|bus| bus.kind == BusKind::Return)
        .unwrap()
        .strip;
    assert_eq!(
        c.live().routing.solo_policy,
        SoloRoutingPolicy::InPlacePaths
    );
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: ret,
            soloed: true,
        },
    );
    let wet = render(&mut c, &media, 1, 4);
    assert_two_clip_golden(&wet.pcm, 0.5, 0.5, "return solo: sends, no dry suppliers");
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: b,
            soloed: true,
        },
    );
    let mixed = render(&mut c, &media, 2, 4);
    assert_two_clip_golden(&mixed.pcm, 0.5, 1.5, "B + return: B dry and both sends");
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: ret,
            muted: true,
        },
    );
    let dry = render(&mut c, &media, 3, 4);
    assert_two_clip_golden(&dry.pcm, 0.0, 1.0, "muted solo return + B: only B dry");
    let mut stored = InMemoryStore::new();
    c.save(&mut stored).unwrap();
    let mut current = controller();
    current.load(&stored).unwrap();
    assert_eq!(render(&mut current, &media, 4, 4).pcm, dry.pcm);

    assert_v24_solo_compatibility(&c, &stored, &media);

    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: b,
            soloed: false,
        },
    );
    assert_two_clip_golden(
        &render(&mut c, &media, 7, 4).pcm,
        0.0,
        0.0,
        "only a muted solo is armed",
    );
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: ret,
            soloed: false,
        },
    );
    assert_two_clip_golden(
        &render(&mut c, &media, 8, 4).pcm,
        1.0,
        1.0,
        "no solos: both dry",
    );
}

/// CB-STRIP-05: fork and edit a real `StripFields` candidate. Only an
/// explicit Project adopt changes the PCM that a fresh Player accepts.
/// This does not test an in-flight runtime republish or UI/Gateway approval.
#[test]
fn cb_strip_05_fader_candidate_adopt_and_undo_render_through_return() {
    let root = scratch("cb-strip-fader-adopt");
    let mut c = controller();
    let (strip, _) = two_clip_send_fixture(&mut c, &root);
    let media = root.join("media");
    let fader = strip_fader_target(&c, strip);

    let before = render(&mut c, &media, 1, 4);
    assert_two_clip_golden(&before.pcm, 1.5, 1.5, "before fork");

    let scope = VariantScope::StripFields {
        strip,
        fields: StripDomainMask([StripField::Fader].into_iter().collect()),
    };
    let adapter = StripFieldsAdapter::new();
    let mut store = DirectoryBranchContentStore::for_bundle(&root);
    let fork = fork_variant_set(
        &mut c,
        &adapter,
        &mut store,
        &SnapshotResolver::new(),
        scope.clone(),
        &SnapshotCancel::new(),
    )
    .unwrap();
    let set = fork.variant_set;
    let candidate = fork.candidate;
    let expected_branch_revision = c.live().variant_sets[&set].branches[&candidate]
        .content
        .revision();
    edit_branch_op(
        &mut c,
        &adapter,
        &mut store,
        &BranchEditOpIntent {
            variant_set: set,
            branch: candidate,
            expected_branch_revision,
            op: BranchEditOp::Project(ProjectOp::SetParameterBase {
                target: fader,
                value: 0.5,
            }),
        },
    )
    .unwrap();

    let staged = render(&mut c, &media, 2, 4);
    assert_eq!(
        staged.pcm, before.pcm,
        "candidate edit must not affect live PCM"
    );
    assert_eq!(staged.crc, before.crc);

    let intent = AdoptIntent {
        variant_set: set,
        branch: candidate,
        expected_project_revision: c.live_revision(),
        expected_branch_revision: c.live().variant_sets[&set].branches[&candidate]
            .content
            .revision(),
        expected_scope_digest: scope_digest(c.live(), &scope).unwrap(),
        approval: ApplyApproval {
            ticket: "approve-fader-only".into(),
        },
    };
    let before_adopt = c.live().clone();
    let receipt = adopt_branch_adapted(
        &mut c,
        &adapter,
        &mut store,
        &AdoptSources {
            assets: None,
            plugins: None,
            runtime: &NoopRuntimePublish,
        },
        &intent,
    )
    .unwrap();
    assert_eq!(receipt.outcome, AdoptOutcome::Applied);
    assert_eq!(receipt.runtime.state, RuntimePublishState::NotRequested);
    assert!(receipt.project.committed);
    assert_eq!(receipt.project.undo_steps, 1);
    assert_eq!(
        receipt.after_revision.0,
        intent.expected_project_revision.0 + 1
    );
    assert_eq!(c.live_revision(), receipt.after_revision);
    assert_eq!(c.live().variant_sets[&set].adopted, candidate);
    // Except for active-branch bookkeeping, only A's declared fader changes.
    let mut expected = before_adopt.clone();
    expected
        .variant_sets
        .insert(set, c.live().variant_sets[&set].clone());
    expected.control.targets.get_mut(&fader).unwrap().base = 0.5;
    assert_eq!(c.live(), &expected);

    let adopted = render(&mut c, &media, 3, 4);
    // A's main contribution is 0.5x and its post-fader send is 0.25x.
    // B's main and send contributions stay 1.0x + 0.5x.
    assert_two_clip_golden(&adopted.pcm, 0.75, 1.5, "adopted fader");

    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before_adopt);
    let undone = render(&mut c, &media, 4, 4);
    assert_eq!(
        undone.pcm, before.pcm,
        "one undo must restore pre-adopt PCM"
    );
    assert_eq!(undone.crc, before.crc);
}

/// SF-VALID-03/04: mute and solo semantics hold through the send
/// path at PCM level — a muted strip's main *and* send contributions
/// are measured silence at the master, and a soloed strip is the
/// only one audible through both paths.
///
/// Topology: tracks A and B on disjoint clip windows
/// (`[0,480)` / `[480,960)`), each with a post-fader send at 0.5 to
/// a shared return bus wired to master; all faders unity.
/// Both audible: each window = 1.0·x (main) + 0.5·x (send) = 1.5·x.
#[test]
fn sf06_mute_solo_pcm_through_sends() {
    let root = scratch("ms");
    let mut c = controller();
    let (strip_a, _) = two_clip_send_fixture(&mut c, &root);
    let media = root.join("media");

    // 4 blocks = 1024 frames: both clip windows plus tail silence.
    let both = render(&mut c, &media, 1, 4);
    assert_two_clip_golden(&both.pcm, 1.5, 1.5, "both audible");

    // Mute A: A's main edge AND its send edge are pruned — A's
    // window is measured silence while B still sounds alone.
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: strip_a,
            muted: true,
        },
    );
    let muted = render(&mut c, &media, 2, 4);
    for (ch, plane) in muted.pcm.iter().enumerate() {
        for (f, s) in plane.iter().enumerate() {
            let expected = if (CLIP_FRAMES..2 * CLIP_FRAMES).contains(&f) {
                fixture_sample_f32(ch, f - CLIP_FRAMES) * 1.5
            } else {
                0.0
            };
            assert_eq!(*s, expected, "mute A: ch{ch} frame{f}");
        }
    }

    // Unmute A, solo A: B's main+send contributions drop to measured
    // silence; A sounds through both paths exactly as before.
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: strip_a,
            muted: false,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: strip_a,
            soloed: true,
        },
    );
    let soloed = render(&mut c, &media, 3, 4);
    for (ch, plane) in soloed.pcm.iter().enumerate() {
        for (f, s) in plane.iter().enumerate() {
            let expected = if f < CLIP_FRAMES {
                fixture_sample_f32(ch, f) * 1.5
            } else {
                0.0
            };
            assert_eq!(*s, expected, "solo A: ch{ch} frame{f}");
        }
    }
}

fn assert_swapped_fixture_pcm(pcm: &[Vec<f32>]) {
    assert_eq!(pcm.len(), 2);
    for (dst, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 3 * 256);
        for (frame, actual) in plane.iter().enumerate() {
            let expected = clip_source_frame(frame).map_or(0.0, |f| fixture_sample_f32(1 - dst, f));
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "dst{dst} frame{frame}"
            );
        }
    }
}

#[test]
fn sf06_explicit_stereo_map_swaps_channels_only_after_approval() {
    let root = scratch("explicit-stereo-map");
    let mut c = controller();
    let out = import_stereo(&mut c, &root, "stereo.wav", 4_800);
    let (track, lane) = add_track_strip(&mut c);
    add_clip(
        &mut c,
        lane,
        out.commit.source_id,
        0,
        u64::try_from(CLIP_FRAMES).unwrap(),
        0,
    );
    let strip = strip_of_track(c.live(), track);
    let master = master_strip(c.live());
    let connection_id = c
        .live()
        .routing
        .connections
        .values()
        .find(|conn| {
            conn.kind == ConnectionKind::Main
                && c.live().routing.strips[&strip]
                    .port_ids
                    .contains(&conn.source)
                && c.live().routing.strips[&master]
                    .port_ids
                    .contains(&conn.destination)
        })
        .unwrap()
        .id;
    let before = c.live().clone();
    let revision = c.live_revision();
    let history_depth = c.history_states().count();
    let before_fingerprint = routing_fingerprint(&before);
    let media = root.join("media");
    let identity = render(&mut c, &media, 1, 3);
    assert_eq!(identity.pcm.len(), 2);
    assert_golden(&identity.pcm, 1.0, "unmapped stereo");

    let map = ExplicitChannelMap {
        entries: vec![1, 0],
    };
    let mut swap = intent(
        &c,
        vec![RoutingEdit::ChangeChannelMap {
            connection: ConnectionRef::Existing(connection_id),
            channel_map: Some(map.clone()),
        }],
    );
    let attempt = |intent| Command {
        expected_revision: revision,
        op: ProjectOp::Routing { intent },
    };
    let err = c.apply(attempt(swap.clone())).unwrap_err();
    assert!(
        err.to_string().contains("routing-requires-decision"),
        "{err}"
    );
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.history_states().count(), history_depth);
    assert_eq!(c.live(), &before);
    let refused = render(&mut c, &media, 2, 3);
    assert_eq!(refused.pcm, identity.pcm);
    assert_eq!(refused.crc, identity.crc);

    swap.approved_conversion = ExplicitConversionPolicy::Approved;
    c.apply(attempt(swap)).unwrap();
    assert_eq!(c.live_revision().0, revision.0 + 1);
    assert_eq!(c.history_states().count(), history_depth + 1);
    // The only persisted change is the single canonical connection map.
    let mut mapped = before.clone();
    mapped
        .routing
        .connections
        .get_mut(&connection_id)
        .unwrap()
        .channel_map = Some(map);
    assert_eq!(c.live(), &mapped);
    assert_ne!(routing_fingerprint(c.live()), before_fingerprint);

    let swapped = render(&mut c, &media, 3, 3);
    assert_swapped_fixture_pcm(&swapped.pcm);

    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), &mapped);
    let reloaded = render(&mut reopened, &media, 4, 3);
    assert_eq!(reloaded.pcm, swapped.pcm);
    assert_eq!(reloaded.crc, swapped.crc);

    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    let undone = render(&mut c, &media, 5, 3);
    assert_eq!(undone.pcm, identity.pcm);
    assert_eq!(undone.crc, identity.crc);
}

/// Independent, nonempty stereo Master samples for a single clip. A muted
/// contribution must be digital zero, not a skipped/absent observation.
fn assert_single_clip_bits(report: &PlayReport, gain: f32, label: &str) {
    assert_eq!(report.frames, 768, "{label}: callback frames");
    assert_eq!(report.pcm.len(), 2, "{label}: channel count");
    for (ch, plane) in report.pcm.iter().enumerate() {
        assert_eq!(plane.len(), 768, "{label}: frame count");
        for (frame, sample) in plane.iter().enumerate() {
            let want = if frame < CLIP_FRAMES && gain != 0.0 {
                fixture_sample_f32(ch, frame) * gain
            } else {
                0.0
            };
            assert_eq!(
                sample.to_bits(),
                want.to_bits(),
                "{label}: ch{ch} frame{frame}"
            );
        }
    }
}

fn assert_muted_solo(
    c: &mut ProjectController,
    media: &Path,
    strip: StripId,
    request: u64,
    muted_project: &Project,
) {
    let ret = c
        .live()
        .routing
        .buses
        .values()
        .find(|bus| bus.kind == BusKind::Return)
        .unwrap()
        .strip;
    // Soloing the muted sender or its return does not override the
    // source's explicit mute, even with both taps present.
    for (offset, soloed) in [(6, strip), (7, ret)] {
        apply(
            c,
            ProjectOp::SetStripSolo {
                strip_id: soloed,
                soloed: true,
            },
        );
        assert_single_clip_bits(
            &render(c, media, request + offset, 3),
            0.0,
            "explicit mute wins over solo",
        );
        assert!(c.undo().unwrap());
        assert_eq!(c.live(), muted_project);
    }
}

fn qualify_mute_follow_mode(
    c: &mut ProjectController,
    store: &mut InMemoryStore,
    media: &Path,
    strip: StripId,
    taps: [synvelis_project::RoutingConnectionId; 2],
) {
    use synvelis_project::routing::SoloRoutingPolicy;
    let policy = c.live().routing.solo_policy;
    // Main=.25*x; these are two different connections with the same
    // destination: Pre=.5*x and Post=.25*.25*x. The independent enabled
    // controls are what distinguish their contributions, not endpoint flags.
    let arms = [
        ([true, true], 0.8125),
        ([true, false], 0.75),
        ([false, true], 0.3125),
        ([false, false], 0.25),
    ];
    for (i, (enable, gain)) in arms.into_iter().enumerate() {
        let edits: Vec<_> = taps
            .into_iter()
            .zip(enable)
            .filter(|(id, enabled)| c.live().routing.connections[id].enabled != *enabled)
            .map(|(id, enabled)| RoutingEdit::SetConnectionEnabled {
                connection: ConnectionRef::Existing(id),
                enabled,
            })
            .collect();
        if !edits.is_empty() {
            apply_intent(c, edits);
        }
        let request = u64::try_from(i + 1).unwrap() * 10;
        let base = c.live().clone();
        let baseline = render(c, media, request, 3);
        assert_single_clip_bits(&baseline, gain, "unmuted independent send taps");
        let revision = c.live_revision();
        apply(
            c,
            ProjectOp::SetStripMute {
                strip_id: strip,
                muted: true,
            },
        );
        assert_eq!(c.live_revision().0, revision.0 + 1);
        let muted_project = c.live().clone();
        // Muting changes only the strip's canonical control value, not the
        // authored routing entities, enabled flags, taps or media authority.
        assert_eq!(muted_project.routing, base.routing);
        assert_eq!(muted_project.sources, base.sources);
        assert_eq!(muted_project.assets, base.assets);
        let muted = render(c, media, request + 1, 3);
        assert_single_clip_bits(&muted, 0.0, "muted default follows all taps");

        if i == 0 {
            assert_muted_solo(c, media, strip, request, &muted_project);
        }

        assert!(c.undo().unwrap());
        assert_eq!(c.live(), &base);
        assert_eq!(render(c, media, request + 2, 3).pcm, baseline.pcm);
        assert!(c.redo().unwrap());
        assert_eq!(c.live(), &muted_project);
        assert_eq!(render(c, media, request + 3, 3).pcm, muted.pcm);

        c.save(store).unwrap();
        let mut reopened = controller();
        reopened.load(store).unwrap();
        assert_eq!(reopened.live(), c.live());
        assert_eq!(reopened.live().routing.solo_policy, policy);
        let head = store.head().unwrap().unwrap();
        let envelope: serde_json::Value =
            serde_json::from_slice(&store.read_snapshot(&head).unwrap()).unwrap();
        if policy == SoloRoutingPolicy::LegacyStripSet {
            assert!(envelope["project"]["routing"].get("solo_policy").is_none());
        } else {
            assert_eq!(
                envelope["project"]["routing"]["solo_policy"],
                "in-place-paths"
            );
        }
        assert_eq!(render(&mut reopened, media, request + 4, 3).pcm, muted.pcm);
        apply(
            &mut reopened,
            ProjectOp::SetStripMute {
                strip_id: strip,
                muted: false,
            },
        );
        assert_eq!(reopened.live(), &base);
        assert_eq!(
            render(&mut reopened, media, request + 5, 3).pcm,
            baseline.pcm
        );

        apply(
            c,
            ProjectOp::SetStripMute {
                strip_id: strip,
                muted: false,
            },
        );
        assert_eq!(c.live(), &base);
    }
}

#[test]
fn sf06_legacy_and_current_route_default_mute_follows_parallel_pre_and_post_sends() {
    use synvelis_project::routing::SoloRoutingPolicy;
    let root = scratch("parallel-muted-taps");
    let mut current = controller();
    let imported = import_stereo(&mut current, &root, "a.wav", 4_800);
    let original_media = fs::read(&imported.blob.path).unwrap();
    assert_eq!(original_media.len(), 44 + 4_800 * 2 * 2);
    let original_sources = current.live().sources.clone();
    let (track, lane) = add_track_strip(&mut current);
    add_clip(
        &mut current,
        lane,
        imported.commit.source_id,
        0,
        u64::try_from(CLIP_FRAMES).unwrap(),
        0,
    );
    let strip = strip_of_track(current.live(), track);
    let fader = strip_fader_target(&current, strip);
    apply(
        &mut current,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );
    let master = master_strip(current.live());
    wire_sends(
        &mut current,
        master,
        &[
            (strip, SendTap::PreFader, 0.5),
            (strip, SendTap::PostFader, 0.25),
        ],
    );
    let send = |tap| {
        current
            .live()
            .routing
            .sends
            .values()
            .find(|s| s.tap == tap)
            .unwrap()
    };
    let pre = send(SendTap::PreFader);
    let post = send(SendTap::PostFader);
    assert_ne!(pre.id, post.id);
    assert_ne!(pre.connection, post.connection);
    assert_ne!(pre.gain_target, post.gain_target);
    let taps = [pre.connection, post.connection];
    let connections = &current.live().routing.connections;
    assert_eq!(
        (
            connections[&taps[0]].source,
            connections[&taps[0]].destination
        ),
        (
            connections[&taps[1]].source,
            connections[&taps[1]].destination
        )
    );

    assert_eq!(
        current.live().routing.solo_policy,
        SoloRoutingPolicy::InPlacePaths
    );
    let mut current_store = InMemoryStore::new();
    current.save(&mut current_store).unwrap();
    let mut legacy_store = legacy_v24_store(&current, &current_store);
    let mut legacy = controller();
    legacy.load(&legacy_store).unwrap();
    assert_eq!(
        legacy.live().routing.solo_policy,
        SoloRoutingPolicy::LegacyStripSet
    );

    let media = root.join("media");
    qualify_mute_follow_mode(&mut current, &mut current_store, &media, strip, taps);
    qualify_mute_follow_mode(&mut legacy, &mut legacy_store, &media, strip, taps);
    assert_eq!(current.live().sources, original_sources);
    assert_eq!(legacy.live().sources, original_sources);
    assert_eq!(fs::read(&imported.blob.path).unwrap(), original_media);
}

#[test]
#[allow(clippy::too_many_lines)] // compare the same authored send through sequential policy transitions
fn sf06_advanced_pre_mute_exception_is_connection_local_and_persisted() {
    use synvelis_project::{SendMuteFollow, SendRef};
    let root = scratch("advanced-individual-pre");
    let mut c = controller();
    let imported = import_stereo(&mut c, &root, "input.wav", 4_800);
    let media = root.join("media");
    let raw = fs::read(&imported.blob.path).unwrap();
    let (track, lane) = add_track_strip(&mut c);
    let strip = strip_of_track(c.live(), track);
    add_clip(
        &mut c,
        lane,
        imported.commit.source_id,
        0,
        u64::try_from(CLIP_FRAMES).unwrap(),
        0,
    );
    let fader = strip_fader_target(&c, strip);
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );
    let master = master_strip(c.live());
    wire_sends(
        &mut c,
        master,
        &[
            (strip, SendTap::PreFader, 0.5),
            (strip, SendTap::PreFader, 0.25),
            (strip, SendTap::PostFader, 0.5),
        ],
    );
    let return_strip = c
        .live()
        .routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Return)
        .unwrap()
        .strip;
    let ids: Vec<_> = c
        .live()
        .routing
        .sends
        .values()
        .map(|send| send.id)
        .collect();
    assert_eq!(ids.len(), 3);
    let [pre, other_pre, post] = [ids[0], ids[1], ids[2]];
    assert_eq!(c.live().routing.sends[&pre].tap, SendTap::PreFader);
    assert_eq!(c.live().routing.sends[&other_pre].tap, SendTap::PreFader);
    assert_eq!(c.live().routing.sends[&post].tap, SendTap::PostFader);
    let chosen = c.live().routing.sends[&pre].connection;
    let others = [
        c.live().routing.sends[&other_pre].connection,
        c.live().routing.sends[&post].connection,
    ];

    // .25 dry + .5 + .25 pre + .125 post.
    assert_single_clip_bits(&render(&mut c, &media, 1, 3), 1.125, "default unmuted");
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: strip,
            muted: true,
        },
    );
    assert_single_clip_bits(&render(&mut c, &media, 2, 3), 0.0, "default mute");
    let before = c.live().clone();
    let revision = c.live_revision();
    let fingerprint = routing_fingerprint(&before);
    let history = c.history_states().count();
    let refused = Command {
        expected_revision: revision,
        op: ProjectOp::SetSendMuteFollow {
            send_id: post,
            mute_follow: SendMuteFollow::IgnoreSourceMute,
        },
    };
    assert!(c.apply(refused).is_err());
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.history_states().count(), history);

    // Select one of two Pre sends sharing the same endpoints. Only it
    // may carry the source's pre-fader PCM.
    apply_intent(
        &mut c,
        vec![RoutingEdit::SetSendMuteFollow {
            send: SendRef::Existing(pre),
            mute_follow: SendMuteFollow::IgnoreSourceMute,
        }],
    );
    assert_eq!(c.live_revision().0, revision.0 + 1);
    assert_eq!(c.history_states().count(), history + 1);
    assert_ne!(routing_fingerprint(c.live()), fingerprint);
    let configured = c.live().clone();
    let routes = configured.routing.audible_routes(&configured.control);
    assert!(routes.allows_connection(chosen, strip, return_strip));
    assert!(!routes.allows_connection(chosen, return_strip, strip));
    assert!(
        others
            .into_iter()
            .all(|id| !routes.allows_connection(id, strip, return_strip))
    );
    assert_single_clip_bits(&render(&mut c, &media, 3, 3), 0.5, "one Pre exception");
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    assert_single_clip_bits(&render(&mut c, &media, 4, 3), 0.0, "undo exception");
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &configured);
    assert_single_clip_bits(&render(&mut c, &media, 5, 3), 0.5, "redo exception");

    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), &configured);
    assert_single_clip_bits(
        &render(&mut reopened, &media, 6, 3),
        0.5,
        "reopened exception",
    );

    // Destination mute and enabled remain independent of source mute.
    apply(
        &mut reopened,
        ProjectOp::SetStripMute {
            strip_id: return_strip,
            muted: true,
        },
    );
    assert_single_clip_bits(&render(&mut reopened, &media, 7, 3), 0.0, "muted return");
    assert!(reopened.undo().unwrap());
    apply_intent(
        &mut reopened,
        vec![RoutingEdit::SetConnectionEnabled {
            connection: ConnectionRef::Existing(chosen),
            enabled: false,
        }],
    );
    assert_single_clip_bits(&render(&mut reopened, &media, 8, 3), 0.0, "disabled Pre");
    assert!(reopened.undo().unwrap());
    assert_eq!(reopened.live(), &configured);

    let revision = reopened.live_revision();
    assert!(
        reopened
            .apply(Command {
                expected_revision: revision,
                op: ProjectOp::SetSendTap {
                    send_id: pre,
                    tap: SendTap::PostFader
                },
            })
            .is_err()
    );
    assert_eq!(reopened.live_revision(), revision);
    assert_eq!(reopened.live(), &configured);
    apply_intent(
        &mut reopened,
        vec![
            RoutingEdit::SetSendMuteFollow {
                send: SendRef::Existing(pre),
                mute_follow: SendMuteFollow::Follow,
            },
            RoutingEdit::SetSendTap {
                send: SendRef::Existing(pre),
                tap: SendTap::PostFader,
            },
        ],
    );
    assert_eq!(reopened.live_revision().0, revision.0 + 1);
    assert_single_clip_bits(
        &render(&mut reopened, &media, 9, 3),
        0.0,
        "explicit Follow then Post",
    );
    assert!(reopened.undo().unwrap());
    assert_eq!(reopened.live(), &configured);

    let (other_track, _) = add_track_strip(&mut reopened);
    let other = strip_of_track(reopened.live(), other_track);
    apply(
        &mut reopened,
        ProjectOp::SetStripSolo {
            strip_id: other,
            soloed: true,
        },
    );
    assert_single_clip_bits(
        &render(&mut reopened, &media, 10, 3),
        0.0,
        "exception does not bypass solo",
    );
    assert_eq!(reopened.live().sources, configured.sources);
    assert_eq!(reopened.live().assets, configured.assets);
    assert_eq!(fs::read(&imported.blob.path).unwrap(), raw);
}

fn assert_three_clip_pcm(report: &PlayReport, gains: [f32; 3], label: &str) {
    assert_eq!(report.frames, 1_536);
    assert_eq!(report.pcm.len(), 2);
    for (ch, plane) in report.pcm.iter().enumerate() {
        assert_eq!(plane.len(), 1_536);
        for (frame, sample) in plane.iter().enumerate() {
            let gain = gains.get(frame / CLIP_FRAMES).copied().unwrap_or(0.0);
            let expected = if gain == 0.0 {
                0.0
            } else {
                fixture_sample_f32(ch, frame % CLIP_FRAMES) * gain
            };
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "{label}: ch{ch} frame{frame}"
            );
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)] // compare one actual mix across consecutive policy transitions
fn sf06_solo_safe_never_promotes_other_return_suppliers_or_overrides_mute() {
    let root = scratch("solo-safe-mix");
    let mut c = controller();
    let input = import_stereo(&mut c, &root, "input.wav", 4_800);
    let mut strips = Vec::new();
    for i in 0..3 {
        let (track, lane) = add_track_strip(&mut c);
        let start = u64::try_from(i * CLIP_FRAMES).unwrap();
        add_clip(
            &mut c,
            lane,
            input.commit.source_id,
            start,
            start + u64::try_from(CLIP_FRAMES).unwrap(),
            0,
        );
        strips.push(strip_of_track(c.live(), track));
    }
    let [a, b, safe] = [strips[0], strips[1], strips[2]];
    let master = master_strip(c.live());
    wire_sends(
        &mut c,
        master,
        &[
            (a, SendTap::PostFader, 0.5),
            (b, SendTap::PostFader, 0.5),
            (safe, SendTap::PostFader, 0.5),
        ],
    );
    let ret = c
        .live()
        .routing
        .buses
        .values()
        .find(|bus| bus.kind == BusKind::Return)
        .unwrap()
        .strip;
    let media = root.join("media");
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: a,
            soloed: true,
        },
    );
    assert_three_clip_pcm(
        &render(&mut c, &media, 1, 6),
        [1.5, 0.0, 0.0],
        "default solo",
    );
    let before = c.live().clone();
    let rev = c.live_revision();
    apply_intent(
        &mut c,
        vec![RoutingEdit::SetSoloSafe {
            strip: StripRef::Existing(safe),
            solo_safe: true,
        }],
    );
    assert_eq!(c.live_revision().0, rev.0 + 1);
    let selected = c.live().clone();
    assert_three_clip_pcm(
        &render(&mut c, &media, 2, 6),
        [1.5, 0.0, 1.5],
        "safe independent C",
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &selected);
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: safe,
            muted: true,
        },
    );
    assert_three_clip_pcm(
        &render(&mut c, &media, 3, 6),
        [1.5, 0.0, 0.0],
        "explicit mute wins over safety",
    );
    assert!(c.undo().unwrap());
    apply_intent(
        &mut c,
        vec![
            RoutingEdit::SetSoloSafe {
                strip: StripRef::Existing(safe),
                solo_safe: false,
            },
            RoutingEdit::SetSoloSafe {
                strip: StripRef::Existing(ret),
                solo_safe: true,
            },
        ],
    );
    assert_three_clip_pcm(
        &render(&mut c, &media, 4, 6),
        [1.5, 0.0, 0.0],
        "safe Return does not pull suppliers",
    );
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: b,
            soloed: true,
        },
    );
    assert_three_clip_pcm(
        &render(&mut c, &media, 5, 6),
        [1.5, 1.5, 0.0],
        "two explicit solos and Safe Return",
    );
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: master,
            muted: true,
        },
    );
    assert_three_clip_pcm(
        &render(&mut c, &media, 6, 6),
        [0.0, 0.0, 0.0],
        "explicit Master mute",
    );
}

#[path = "sf06_send_path_pcm/pcm_switch.rs"]
mod pcm_switch;

#[path = "sf06_send_path_pcm/stateful_fanout.rs"]
mod stateful_fanout;
