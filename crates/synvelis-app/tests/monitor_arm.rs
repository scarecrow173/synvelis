//! RCD-03 app Arm/Monitoring UX headless fixture（synvelis#117
//! slice）— `syn.monitoring.*` ops と `syn.monitoring.state` 投影を
//! test-spec E1–E7 で検証する。
//!
//! - E1: Off/Auto/On × Arm × Transport × Punch × Mute/Solo の
//!   route 行列（`synvelis-recording::decide` 消費結果の投影）。
//! - E2: Punch 境界の半開 `[in, out)` segment と live route。
//! - E3: Hardware Direct Unknown/UserReported/DeviceControlled と
//!   double-monitor notice。
//! - E4: `input_output_ready == false` の `input_unavailable`。
//! - E5: view/window/transport 系 op が monitor 状態を変えない。
//! - E6: latency/low-latency 投影（`LatencyReport::resolve`/
//!   `prepare_low_latency`）。
//! - E7: session 未開始の正直な投影（route/segment を捏造しない）。
//!
//! 実 Device/Capture/Software Monitor PCM・実 GUI/multi-window/
//! focus は本 slice の対象外（NotRun — test-spec 参照）。本 fixture
//! は headless の状態機械と投影のみを検証し、可聴結果を主張しない。

use serde_json::{Value, json};

use ruviform_ui::ipc::{ErrorBody, Event};
use ruviform_ui::{BackendReport, DataRegistry, UiRuntime};

use synvelis_app::{AppService, SynvelisApp};
use synvelis_project::{LaneId, ProjectOp, StripId, TrackId};
use synvelis_workspace::ProjectSession;

fn backend() -> BackendReport {
    BackendReport::available("webview2", "test-1.0".to_string())
}

fn apply(session: &mut ProjectSession, op: ProjectOp) {
    let rev = session.revision();
    session.apply(op, rev).expect("fixture op");
}

/// clock epoch 1 件 + track/strip/lane を 2 組持つ app を組み立てる。
/// 返すのは `(app, [(track, strip, lane); 2])`。
fn fixture_app() -> (SynvelisApp, Vec<(TrackId, StripId, LaneId)>) {
    let mut app = SynvelisApp::new(backend());
    let session = app.workspace_mut().session_mut();
    apply(
        session,
        ProjectOp::RegisterClockEpoch {
            description: "monitor-fixture".into(),
        },
    );
    let mut tracks = Vec::new();
    for name in ["a", "b"] {
        apply(session, ProjectOp::AddTrack { name: name.into() });
        let track = *session.project().tracks.keys().next_back().expect("track");
        apply(session, ProjectOp::AddTrackStrip { track_id: track });
        let strip = session
            .project()
            .routing
            .strip_of_track(track)
            .expect("strip")
            .id;
        apply(session, ProjectOp::AddLane { track_id: track });
        let lane = *session.project().tracks[&track]
            .lane_ids
            .last()
            .expect("lane");
        tracks.push((track, strip, lane));
    }
    (app, tracks)
}

fn set_decl(app: &mut SynvelisApp, params: &Value) {
    app.op_monitoring_set(params).expect("syn.monitoring.set");
}

fn punch(app: &mut SynvelisApp, params: &Value) {
    app.op_monitoring_punch(params)
        .expect("syn.monitoring.punch");
}

fn transport(app: &mut SynvelisApp, params: &Value) {
    app.op_monitoring_transport(params)
        .expect("syn.monitoring.transport");
}

/// 既定 session: `transport_start=0`・`stop=960` tick・48 kHz。
/// 既定 tempo 120 BPM / 960 PPQN では 960 tick = 24000 frame。
fn session_start(app: &mut SynvelisApp) {
    app.op_monitoring_session(&json!({
        "action": "start",
        "transport_start": 0,
        "stop": 960,
        "sample_rate": 48000,
    }))
    .expect("syn.monitoring.session start");
}

fn state(app: &SynvelisApp) -> Value {
    app.op_monitoring_state()
}

fn track_row<'a>(state: &'a Value, tagged: &str) -> &'a Value {
    state["tracks"]
        .as_array()
        .expect("tracks array")
        .iter()
        .find(|t| t["track"] == tagged)
        .unwrap_or_else(|| panic!("no track row for {tagged}"))
}

fn route_of(app: &SynvelisApp, tagged: &str) -> String {
    track_row(&state(app), tagged)["route"]
        .as_str()
        .expect("route")
        .to_owned()
}

fn notice_list(state: &Value, key: &str) -> Vec<String> {
    state["notices"][key]
        .as_array()
        .expect("notice array")
        .iter()
        .map(|v| v.as_str().expect("tagged id").to_owned())
        .collect()
}

fn strip_op(app: &mut SynvelisApp, op: ProjectOp) {
    let session = app.workspace_mut().session_mut();
    apply(session, op);
}

fn revision_of(app: &SynvelisApp) -> u64 {
    app.project_info()["revision"].as_u64().unwrap()
}

// -- E7: session 未開始の正直な投影 -----------------------------------------

/// session 未開始では `session.active == false`・segments 空・
/// latency は `Unknown`/`Unavailable:NotPrepared`。宣言の静的投影は
/// 返るが route/segment は捏造しない（`decide(ctx, Stopped, false)`
/// の結果のみ）。Hardware Direct `Unknown` は `unknown` のまま
/// `device_controlled` に偽装しない。
#[test]
fn e7_inactive_session_projection_is_honest() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "arm": "on",
            "monitor": "auto",
            "input_output_ready": true,
        }),
    );

    let s = state(&app);
    assert_eq!(s["session"]["active"], false);
    assert_eq!(s["session"]["transport"], Value::Null);
    assert_eq!(s["segments"], json!([]));
    assert_eq!(s["tracks_omitted"], 0);
    assert_eq!(s["latency"]["resolution"]["quality"], "unknown");
    assert_eq!(s["latency"]["low_latency"]["state"], "unavailable");
    assert_eq!(s["latency"]["low_latency"]["reason"], "not_prepared");

    let row = track_row(&s, &track.to_tagged());
    assert_eq!(row["in_project"], true);
    assert_eq!(row["arm"], "on");
    assert_eq!(row["monitor"], "auto");
    assert_eq!(row["binding"]["kind"], "stereo");
    // Auto + Arm + Stopped は decide の規則上 Input — 捏造ではなく
    // crate 意味論の投影。
    assert_eq!(row["route"], "input");
    // Hardware Direct は既定 Unknown のまま正直に投影される。
    assert_eq!(row["hardware_direct"]["state"], "unknown");
    assert_eq!(row["notices"]["hardware_direct_unknown"], true);
    assert!(notice_list(&s, "hardware_direct_unknown").contains(&track.to_tagged()));
}

// -- E1: Off/Auto/On × Arm × Transport × Punch × Mute/Solo ------------------

/// route 行列: monitor mode × arm × transport 位相 × gate ×
/// mute/solo の組合せで `decide` の投影 route が変わること。
/// Punch gate `[480, 720)` tick（120 BPM では frame [12000,18000)）。
#[test]
fn e1_route_matrix_off_auto_on_x_transport_x_punch_x_mute_solo() {
    let (mut app, tracks) = fixture_app();
    let (ta, sa, _) = tracks[0];
    let (tb, sb, _) = tracks[1];
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 480, "punch_out": 720}),
    );
    for t in [ta, tb] {
        set_decl(
            &mut app,
            &json!({
                "track": t.to_tagged(),
                "arm": "on",
                "monitor": "auto",
                "input_output_ready": true,
            }),
        );
    }
    session_start(&mut app);

    // 停止中: phase=stopped。Auto+Arm は Stopped でも Input。
    let s = state(&app);
    assert_eq!(s["session"]["transport"], "stopped");
    assert_eq!(s["session"]["gate"], "punch");
    assert_eq!(track_row(&s, &ta.to_tagged())["route"], "input");

    // 再生開始・punch 前: gate 閉 → Playback。
    transport(&mut app, &json!({"action": "play"}));
    let s = state(&app);
    assert_eq!(s["session"]["phase"], "punch_wait");
    assert_eq!(track_row(&s, &ta.to_tagged())["route"], "playback");

    // punch 内へ seek: gate 開 → Input。
    transport(&mut app, &json!({"action": "seek", "position": 600}));
    let s = state(&app);
    assert_eq!(s["session"]["phase"], "punch_open");
    assert_eq!(track_row(&s, &ta.to_tagged())["route"], "input");

    // punch out 以降: PostRoll・gate 閉 → Playback。
    transport(&mut app, &json!({"action": "seek", "position": 800}));
    let s = state(&app);
    assert_eq!(s["session"]["phase"], "post_roll");
    assert_eq!(track_row(&s, &ta.to_tagged())["route"], "playback");

    // Monitor Off + Arm On + gate 開 → Playback 抑制で Muted。
    transport(&mut app, &json!({"action": "seek", "position": 600}));
    set_decl(
        &mut app,
        &json!({"track": ta.to_tagged(), "monitor": "off"}),
    );
    assert_eq!(route_of(&app, &ta.to_tagged()), "muted");

    // Monitor On + ready → gate に依らず Input。
    set_decl(
        &mut app,
        &json!({"track": ta.to_tagged(), "monitor": "on", "input_output_ready": true}),
    );
    assert_eq!(route_of(&app, &ta.to_tagged()), "input");

    // Monitor On + !ready → Playback フォールバック + notice（E4 も兼ねる）。
    set_decl(
        &mut app,
        &json!({"track": ta.to_tagged(), "input_output_ready": false}),
    );
    let s = state(&app);
    let row = track_row(&s, &ta.to_tagged());
    assert_eq!(row["route"], "playback");
    assert_eq!(row["notices"]["input_unavailable"], true);
    assert!(notice_list(&s, "input_unavailable").contains(&ta.to_tagged()));

    // Arm Off + Auto → Input route は Arm 必須なので Playback。
    set_decl(
        &mut app,
        &json!({"track": ta.to_tagged(), "arm": "off", "monitor": "auto", "input_output_ready": true}),
    );
    assert_eq!(route_of(&app, &ta.to_tagged()), "playback");

    // Mute/Solo は project strip 権威。Monitor Off + Arm Off の
    // Playback route にだけ作用する。
    for t in [ta, tb] {
        set_decl(
            &mut app,
            &json!({"track": t.to_tagged(), "arm": "off", "monitor": "off"}),
        );
    }
    assert_eq!(route_of(&app, &ta.to_tagged()), "playback");
    assert_eq!(route_of(&app, &tb.to_tagged()), "playback");

    // track_a mute → Muted（track_b は無変化）。
    strip_op(
        &mut app,
        ProjectOp::SetStripMute {
            strip_id: sa,
            muted: true,
        },
    );
    let s = state(&app);
    assert_eq!(track_row(&s, &ta.to_tagged())["route"], "muted");
    assert_eq!(track_row(&s, &ta.to_tagged())["muted"], true);
    assert_eq!(track_row(&s, &tb.to_tagged())["route"], "playback");

    // mute 解除 + track_b solo → any_solo で track_a は Muted、
    // soloed の track_b は Playback のまま。
    strip_op(
        &mut app,
        ProjectOp::SetStripMute {
            strip_id: sa,
            muted: false,
        },
    );
    strip_op(
        &mut app,
        ProjectOp::SetStripSolo {
            strip_id: sb,
            soloed: true,
        },
    );
    let s = state(&app);
    assert_eq!(track_row(&s, &ta.to_tagged())["route"], "muted");
    assert_eq!(track_row(&s, &ta.to_tagged())["soloed"], false);
    assert_eq!(track_row(&s, &tb.to_tagged())["route"], "playback");
    assert_eq!(track_row(&s, &tb.to_tagged())["soloed"], true);
}

// -- E2: Punch 境界の半開区間 ----------------------------------------------

/// `MonitorProbe` が生成する segment は session 全域を連続・非重複・
/// 半開 `[in, out)` で覆い、punch 境界で正確に分割される。live route
/// は境界 tick で half-open 規則（in は開・out は閉）に従う。
#[test]
fn e2_punch_segments_are_contiguous_half_open() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 480, "punch_out": 720}),
    );
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "arm": "on",
            "monitor": "auto",
            "input_output_ready": true,
        }),
    );
    session_start(&mut app);
    transport(&mut app, &json!({"action": "play"}));

    let s = state(&app);
    let session_end = s["session"]["session_end_frames"].as_i64().expect("end");
    assert!(session_end > 0);
    let track_segments = s["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .find(|t| t["track"] == track.to_tagged())
        .expect("track segments");
    assert_eq!(track_segments["truncated"], false);
    let segs = track_segments["segments"].as_array().expect("segment list");
    assert!(segs.len() >= 3, "punch gate must split into >= 3 regions");

    // 連続・非重複・半開: 各区間の start == 前区間の end、
    // 全体で [0, session_end) を覆う。
    assert_eq!(segs[0]["start"], 0);
    assert_eq!(segs.last().expect("last")["end"], session_end);
    for w in segs.windows(2) {
        assert_eq!(w[0]["end"], w[1]["start"], "segments must be contiguous");
    }
    for seg in segs {
        assert!(seg["start"].as_i64().unwrap() < seg["end"].as_i64().unwrap());
    }

    // gate_open の true 区間は連続した 1 塊（punch 区間）。
    let flags: Vec<bool> = segs
        .iter()
        .map(|g| g["gate_open"].as_bool().expect("gate_open"))
        .collect();
    let mut open_runs = 0usize;
    let mut prev = false;
    for &f in &flags {
        if f && !prev {
            open_runs += 1;
        }
        prev = f;
    }
    assert_eq!(open_runs, 1, "gate_open must be one contiguous run");
    assert!(flags.contains(&true) && flags.contains(&false));

    // 半開境界: punch_in tick は開、punch_out tick は閉。
    transport(&mut app, &json!({"action": "seek", "position": 479}));
    assert_eq!(
        track_row(&state(&app), &track.to_tagged())["route"],
        "playback"
    );
    transport(&mut app, &json!({"action": "seek", "position": 480}));
    assert_eq!(
        track_row(&state(&app), &track.to_tagged())["route"],
        "input"
    );
    transport(&mut app, &json!({"action": "seek", "position": 720}));
    assert_eq!(
        track_row(&state(&app), &track.to_tagged())["route"],
        "playback"
    );

    // punch clear → Normal gate（transport_start から連続 open）。
    // session active 中は変更不可なので stop → clear → 再 start。
    app.op_monitoring_session(&json!({"action": "stop"}))
        .expect("session stop");
    punch(&mut app, &json!({"action": "clear"}));
    session_start(&mut app);
    transport(&mut app, &json!({"action": "play"}));
    let s = state(&app);
    assert_eq!(s["session"]["gate"], "normal");
    let segs = s["segments"][0]["segments"].as_array().expect("segments");
    assert!(
        segs.iter().all(|g| g["gate_open"] == true),
        "normal gate must be open for the whole session"
    );
}

// -- E2b: 長尺 session の gate_open 投影 --------------------------------------

/// `session_end` が旧 `SEGMENT_CAP`（256 block × 旧 feed 4096 frame
/// ≈ 22 秒）を超えても、併合済み segment が session 全域を覆い、
/// 末尾付近の live route が `gate_open = true` を正しく引くこと。
/// 併合が無いと block 粒度の segment が cap で打ち切られ、
/// cap 以遠の position で `gate_open` が `false` に倒れて
/// Playback 誤投影になる regression を防ぐ。
#[test]
fn monitoring_long_session_keeps_gate_open_projection() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "arm": "on",
            "monitor": "auto",
            "input_output_ready": true,
        }),
    );
    // 100000 tick × 25 frame/tick = 2,500,000 frame（旧 cap 超）。
    app.op_monitoring_session(&json!({
        "action": "start",
        "transport_start": 0,
        "stop": 100_000,
        "sample_rate": 48000,
    }))
    .expect("session start");
    transport(&mut app, &json!({"action": "play"}));

    let s = state(&app);
    let end = s["session"]["session_end_frames"].as_i64().expect("end");
    assert!(end > 1_048_576, "fixture must exceed the old segment cap");
    let row = s["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .find(|t| t["track"] == track.to_tagged())
        .expect("track segments");
    assert_eq!(row["truncated"], false);
    let segs = row["segments"].as_array().expect("segment list");
    // Normal gate は全域 open・同一決定なので併合で 1 区間。
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0]["start"], 0);
    assert_eq!(segs[0]["end"], end);
    assert_eq!(segs[0]["gate_open"], true);

    // 末尾近く（frame 2,475,000）でも gate_open が引けて Input。
    transport(&mut app, &json!({"action": "seek", "position": 99000}));
    assert_eq!(route_of(&app, &track.to_tagged()), "input");
}

// -- E3: Hardware Direct 状態と二重監視 notice --------------------------------

/// Hardware Direct は外部観測の verbatim 投影: `Unknown` は
/// `unknown` のまま notice を立て、`device_controlled` に偽装
/// しない。Input route + 外部観測 active で `double_monitoring`。
#[test]
fn e3_hardware_direct_states_and_double_monitoring() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "monitor": "on",
            "input_output_ready": true,
        }),
    );

    // 既定 Unknown → 正直な notice、route は Input。
    let s = state(&app);
    let row = track_row(&s, &track.to_tagged());
    assert_eq!(row["hardware_direct"]["state"], "unknown");
    assert_eq!(row["notices"]["hardware_direct_unknown"], true);
    assert_eq!(row["route"], "input");

    // UserReported + observed active → Input route で二重監視警告。
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "hardware_direct": {"state": "user_reported", "observed_active": true},
        }),
    );
    let s = state(&app);
    let row = track_row(&s, &track.to_tagged());
    assert_eq!(row["hardware_direct"]["state"], "user_reported");
    assert_eq!(row["hardware_direct"]["observed_active"], true);
    assert_eq!(row["notices"]["double_monitoring"], true);
    assert!(notice_list(&s, "double_monitoring").contains(&track.to_tagged()));
    assert_eq!(row["notices"]["hardware_direct_unknown"], false);

    // DeviceControlled + 未観測 → どちらの notice も立たない。
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "hardware_direct": {"state": "device_controlled"},
        }),
    );
    let s = state(&app);
    let row = track_row(&s, &track.to_tagged());
    assert_eq!(row["hardware_direct"]["state"], "device_controlled");
    assert_eq!(row["hardware_direct"]["observed_active"], Value::Null);
    assert_eq!(row["notices"]["double_monitoring"], false);
    assert_eq!(row["notices"]["hardware_direct_unknown"], false);
    assert_eq!(
        notice_list(&s, "hardware_direct_unknown"),
        Vec::<String>::new()
    );
}

// -- E4: input unavailable ---------------------------------------------------

/// Monitor On + `input_output_ready == false` は Playback
/// フォールバック + `input_unavailable` notice。Monitor Auto/Off
/// では立たない（notice は Monitor On 専用の decide 規則）。
#[test]
fn e4_input_unavailable_is_explicit() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "monitor": "on",
            "input_output_ready": false,
        }),
    );
    let s = state(&app);
    let row = track_row(&s, &track.to_tagged());
    assert_eq!(row["route"], "playback");
    assert_eq!(row["notices"]["input_unavailable"], true);
    assert!(notice_list(&s, "input_unavailable").contains(&track.to_tagged()));

    // Auto + !ready → input_unavailable は立たない。
    set_decl(
        &mut app,
        &json!({"track": track.to_tagged(), "monitor": "auto"}),
    );
    let s = state(&app);
    assert_eq!(
        track_row(&s, &track.to_tagged())["notices"]["input_unavailable"],
        false
    );
    assert_eq!(notice_list(&s, "input_unavailable"), Vec::<String>::new());
}

// -- E5: view/window/transport 系 op の不変性 ---------------------------------

/// view/window 系 read op と project transport 変更は monitor
/// session 状態を一切変えない（multi-window/focus の実 GUI 行は
/// `NotRun` — headless では op 面の不変性のみ検証）。
#[test]
fn e5_view_window_and_project_transport_do_not_change_monitor_state() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "arm": "on",
            "monitor": "auto",
            "input_output_ready": true,
        }),
    );
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 480, "punch_out": 720}),
    );
    session_start(&mut app);
    transport(&mut app, &json!({"action": "play"}));
    transport(&mut app, &json!({"action": "seek", "position": 600}));

    let before = state(&app);
    // view/window 系 read op + project transport（monitor transport
    // とは別系統）を実行しても monitor 投影は不変。
    let _ = app.op_view_list();
    let _ = app.op_window_list();
    let _ = app.workspace_info();
    app.transport_set(true);
    let after = state(&app);
    assert_eq!(before, after);
}

// -- E6: latency / low-latency 投影 -------------------------------------------

/// `syn.monitoring.latency` の注入値が `LatencyReport::resolve` /
/// `prepare_low_latency` の結果として投影される。`round_trip` は
/// authoritative で `reported` は除外計上、`Measured` は Clock Epoch
/// 確定時のみ維持される。`readiness` 欠落は `Unavailable` + reason
/// を正直に返し、latency 自体は隠さない。
#[test]
fn e6_latency_and_low_latency_projection() {
    let (mut app, _) = fixture_app();

    app.op_monitoring_latency(&json!({
        "report": {
            "round_trip": {
                "frames": 640,
                "quality": "measured",
                "basis": "round_trip_measured",
                "clock_epoch": 7,
            },
            "reported": [
                {"frames": 10, "quality": "reported", "basis": "callback_reported", "clock_epoch": null},
            ],
            "reported_verified": false,
        },
        "readiness": {"prepared": true, "input_ready": true, "output_ready": true},
        "tone_difference": false,
    }))
    .expect("latency inject");

    let s = state(&app);
    let latency = &s["latency"];
    assert_eq!(latency["resolution"]["total_frames"], 640);
    assert_eq!(latency["resolution"]["quality"], "measured");
    assert_eq!(latency["resolution"]["basis"], "round_trip_measured");
    assert_eq!(latency["resolution"]["clock_epoch"], 7);
    // round_trip authoritative → reported は合計へ再加算されず除外計上。
    assert_eq!(latency["resolution"]["excluded_reported"], 1);
    assert_eq!(latency["low_latency"]["state"], "ready");
    assert_eq!(latency["low_latency"]["reason"], Value::Null);
    assert_eq!(latency["low_latency"]["tone_difference"], false);

    // tone_difference 既知 → Degraded（利用可能だが音質差あり）。
    app.op_monitoring_latency(&json!({"tone_difference": true}))
        .expect("tone_difference");
    assert_eq!(state(&app)["latency"]["low_latency"]["state"], "degraded");

    // readiness 欠落 → Unavailable:NotPrepared。latency は保持。
    app.op_monitoring_latency(&json!({
        "readiness": {"prepared": false, "input_ready": true, "output_ready": true},
    }))
    .expect("readiness");
    let s = state(&app);
    assert_eq!(s["latency"]["low_latency"]["state"], "unavailable");
    assert_eq!(s["latency"]["low_latency"]["reason"], "not_prepared");
    assert_eq!(s["latency"]["resolution"]["total_frames"], 640);

    // input 未準備 → InputNotReady 優先順位。
    app.op_monitoring_latency(&json!({
        "readiness": {"prepared": true, "input_ready": false, "output_ready": false},
    }))
    .expect("readiness");
    assert_eq!(
        state(&app)["latency"]["low_latency"]["reason"],
        "input_not_ready"
    );
}

// -- 付帯: project 非破壊・service 配線 ----------------------------------------

/// `syn.monitoring.set` は他 track の lane・未知 track を
/// `INVALID_PARAMS` で拒否し、`syn.monitoring.latency` は
/// 非 bool の `tone_difference` を拒否する（malformed を
/// 黙って捨てない）。
#[test]
fn monitoring_set_rejects_invalid_params() {
    let (mut app, tracks) = fixture_app();
    let (ta, _, la) = tracks[0];
    let (tb, _, _) = tracks[1];

    // track B の宣言に track A の lane を bind → 拒否。
    let err = app
        .op_monitoring_set(&json!({
            "track": tb.to_tagged(),
            "lane": la.to_tagged(),
        }))
        .expect_err("foreign lane must be rejected");
    assert_eq!(err.code, "invalid_params");

    // 未知 track → 拒否。
    let err = app
        .op_monitoring_set(&json!({
            "track": "track-00000000000000000000000000000000",
            "arm": "on",
        }))
        .expect_err("unknown track must be rejected");
    assert_eq!(err.code, "invalid_params");

    // 正当な lane は通る。
    app.op_monitoring_set(&json!({
        "track": ta.to_tagged(),
        "lane": la.to_tagged(),
    }))
    .expect("own lane accepted");

    // tone_difference の非 bool は INVALID_PARAMS。
    let err = app
        .op_monitoring_latency(&json!({"tone_difference": "yes"}))
        .expect_err("non-bool tone_difference must be rejected");
    assert_eq!(err.code, "invalid_params");
}

/// session 観測値（`input_output_ready`/`hardware_direct`）・
/// session/transport/latency は project revision・永続化・Undo を
/// 一切変更しない。authored 宣言・punch は write-through で
/// revision を進めるため、baseline はそれらの確定後に取る。
#[test]
fn monitoring_runtime_state_does_not_mutate_project() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "arm": "on",
            "monitor": "auto",
        }),
    );
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 480, "punch_out": 720}),
    );
    let revision_before = app.project_info()["revision"].clone();

    // 観測値のみの patch は宣言を生やさず revision を消費しない。
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "input_output_ready": true,
            "hardware_direct": {"state": "user_reported", "observed_active": true},
        }),
    );
    session_start(&mut app);
    transport(&mut app, &json!({"action": "play"}));
    app.op_monitoring_latency(&json!({
        "readiness": {"prepared": true, "input_ready": true, "output_ready": true},
    }))
    .expect("latency");
    let _ = state(&app);

    assert_eq!(app.project_info()["revision"], revision_before);
    // session stop 後も宣言・punch は project に保持され revision は不変。
    app.op_monitoring_session(&json!({"action": "stop"}))
        .expect("session stop");
    assert_eq!(state(&app)["session"]["active"], false);
    assert_eq!(app.project_info()["revision"], revision_before);
    let s = state(&app);
    let row = track_row(&s, &track.to_tagged());
    assert_eq!(row["arm"], "on");
    assert_eq!(row["monitor"], "auto");
    assert_eq!(row["input_output_ready"], true);
    assert_eq!(s["punch_marks"]["punch_in"], 480);
}

/// session active 中の punch 変更は従来どおり拒否される — gate は
/// session 開始時に `plan.gate` へ確定済みであり、稼働中に
/// `project.monitoring.punch` を書き換えると表示と gate が乖離する
/// ため（session 層の制約。project op 自体は制約を持たない）。
#[test]
fn punch_rejected_while_monitor_session_active() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    set_decl(
        &mut app,
        &json!({"track": track.to_tagged(), "arm": "on", "monitor": "auto"}),
    );
    session_start(&mut app);

    let err = app
        .op_monitoring_punch(&json!({"action": "set", "punch_in": 1, "punch_out": 2}))
        .expect_err("punch during active session must be rejected");
    assert_eq!(err.code, "invalid_params");
    // project 側の punch は不変。
    assert_eq!(
        app.workspace().session().project().monitoring.punch,
        synvelis_project::monitoring_data::PunchMarks::default()
    );

    // stop 後は再び変更できる。
    app.op_monitoring_session(&json!({"action": "stop"}))
        .expect("session stop");
    punch(&mut app, &json!({"action": "in", "tick": 100}));
    assert_eq!(state(&app)["punch_marks"]["punch_in"], 100);
}

/// authored 宣言（`lane`/`arm`/`monitor`/`binding`）と punch は
/// `ProjectOp` 経由で `project.monitoring` に write-through され、
/// revision・undo・宣言の fold に反映される。session 観測値のみの
/// patch は revision を消費しない。
#[test]
fn monitoring_declarations_write_through_project() {
    let (mut app, tracks) = fixture_app();
    let (track, _, lane) = tracks[0];

    let rev0 = revision_of(&app);
    set_decl(&mut app, &json!({"track": track.to_tagged(), "arm": "on"}));
    assert_eq!(revision_of(&app), rev0 + 1);
    {
        let project = app.workspace().session().project();
        let d = &project.monitoring.tracks[&track];
        assert_eq!(d.arm, synvelis_project::monitoring_data::ArmState::On);
        assert_eq!(
            d.monitor,
            synvelis_project::monitoring_data::MonitorState::Off
        );
        assert_eq!(d.lane, None);
    }

    // patch は既存宣言に畳まれ、未指定 field を保持する。
    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "monitor": "auto",
            "lane": lane.to_tagged(),
        }),
    );
    {
        let project = app.workspace().session().project();
        let d = &project.monitoring.tracks[&track];
        assert_eq!(d.arm, synvelis_project::monitoring_data::ArmState::On);
        assert_eq!(
            d.monitor,
            synvelis_project::monitoring_data::MonitorState::Auto
        );
        assert_eq!(d.lane, Some(lane));
    }

    // punch は authored 宣言として project に書かれる。
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 480, "punch_out": 720}),
    );
    {
        let project = app.workspace().session().project();
        assert_eq!(
            project.monitoring.punch.punch_in,
            Some(synvelis_project::MusicalTick::new(480))
        );
        assert_eq!(
            project.monitoring.punch.punch_out,
            Some(synvelis_project::MusicalTick::new(720))
        );
    }

    // undo は punch → 宣言の順に project 状態を復元する。
    app.workspace_mut().session_mut().undo().expect("undo");
    assert_eq!(
        app.workspace().session().project().monitoring.punch,
        synvelis_project::monitoring_data::PunchMarks::default()
    );
    assert!(
        app.workspace()
            .session()
            .project()
            .monitoring
            .tracks
            .contains_key(&track)
    );

    // session 観測値のみの patch は revision を消費しない。
    let rev = revision_of(&app);
    set_decl(
        &mut app,
        &json!({"track": track.to_tagged(), "input_output_ready": true}),
    );
    assert_eq!(revision_of(&app), rev);

    // clear は宣言を project から除去する（観測 overlay も消える）。
    // 宣言も観測も無い track は state の tracks 投影に現れない。
    set_decl(
        &mut app,
        &json!({"track": track.to_tagged(), "clear": true}),
    );
    assert!(
        app.workspace()
            .session()
            .project()
            .monitoring
            .tracks
            .is_empty()
    );
    let s = state(&app);
    assert!(
        s["tracks"]
            .as_array()
            .expect("tracks")
            .iter()
            .all(|t| t["track"] != track.to_tagged())
    );
}

/// authored 宣言・punch は `project_save`/`project_open` を越えて
/// 再水和され、session 観測値・稼働 session は reset される。
/// `project.new` は新 project の空の monitoring 状態を映す。
#[test]
fn monitoring_state_survives_project_save_open() {
    let mut app = SynvelisApp::new(backend());
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv117-monitor-{}-roundtrip", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.to_string_lossy().to_string();
    app.project_new(&path, Some("mon")).expect("project.new");

    // fixture と同じ track/strip/lane を新 project 上に組み立てる。
    let (track, lane) = {
        let session = app.workspace_mut().session_mut();
        apply(
            session,
            ProjectOp::RegisterClockEpoch {
                description: "monitor-persist".into(),
            },
        );
        apply(session, ProjectOp::AddTrack { name: "vox".into() });
        let track = *session.project().tracks.keys().next_back().expect("track");
        apply(session, ProjectOp::AddTrackStrip { track_id: track });
        apply(session, ProjectOp::AddLane { track_id: track });
        let lane = *session.project().tracks[&track]
            .lane_ids
            .last()
            .expect("lane");
        (track, lane)
    };

    set_decl(
        &mut app,
        &json!({
            "track": track.to_tagged(),
            "arm": "on",
            "monitor": "auto",
            "lane": lane.to_tagged(),
            "input_output_ready": true,
        }),
    );
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 480, "punch_out": 720}),
    );
    session_start(&mut app);
    transport(&mut app, &json!({"action": "play"}));
    app.project_save().expect("project.save");

    app.project_open(&path).expect("project.open");

    // authored 宣言・punch は復元される。
    let s = state(&app);
    let row = track_row(&s, &track.to_tagged());
    assert_eq!(row["declared"], true);
    assert_eq!(row["arm"], "on");
    assert_eq!(row["monitor"], "auto");
    assert_eq!(row["lane"], lane.to_tagged().as_str());
    assert_eq!(s["punch_marks"]["punch_in"], 480);
    assert_eq!(s["punch_marks"]["punch_out"], 720);
    {
        let project = app.workspace().session().project();
        assert_eq!(project.monitoring.tracks.len(), 1);
        assert_eq!(
            project.monitoring.punch.punch_in,
            Some(synvelis_project::MusicalTick::new(480))
        );
    }
    // session 観測値・稼働 session は永続化されず reset される。
    assert_eq!(s["session"]["active"], false);
    assert_eq!(row["input_output_ready"], false);
    assert_eq!(
        row["hardware_direct"]["state"], "unknown",
        "hardware-direct observation must not persist"
    );

    // project.new は新 project の空 monitoring を映す。
    let dir2 = synvelis_test_support::test_tmp_dir()
        .join(format!("sv117-monitor-{}-fresh", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir2);
    app.project_new(&dir2.to_string_lossy(), Some("fresh"))
        .expect("project.new");
    let s2 = state(&app);
    assert_eq!(s2["tracks"], json!([]));
    assert_eq!(s2["punch_marks"]["punch_in"], Value::Null);
    assert_eq!(s2["punch_marks"]["punch_out"], Value::Null);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// `syn.monitoring.*` が OPS 一覧と dispatch 経路に登録され、
/// `syn.monitoring.state` が wire 経由で正直な空投影を返す。
#[test]
fn service_registers_monitoring_ops() {
    let mut rt = UiRuntime::new(DataRegistry::new());
    rt.register_service(AppService::new(SynvelisApp::new(backend())))
        .expect("register AppService");
    for op in [
        "syn.monitoring.set",
        "syn.monitoring.punch",
        "syn.monitoring.transport",
        "syn.monitoring.session",
        "syn.monitoring.latency",
        "syn.monitoring.state",
    ] {
        assert!(
            synvelis_app::OPS.iter().any(|o| o.name == op),
            "{op} missing from OPS"
        );
    }
    let events = rt.dispatch_op("test-1", "syn.monitoring.state", json!({}));
    let (ok, data, error) = events
        .iter()
        .find_map(|e| match e {
            Event::Result {
                ok, data, error, ..
            } => Some((*ok, data.clone(), error.clone())),
            _ => None,
        })
        .expect("result event");
    assert!(ok, "op failed: {error:?}");
    let data: Value = data.expect("result data");
    assert_eq!(data["session"]["active"], false);
    assert_eq!(data["segments"], json!([]));
    // error 型は dispatch 経路の型を明示するため残す。
    let _: Option<ErrorBody> = error;
}

// -- E8: Loop/PunchInLoop + count-in/pre-roll session 宣言 --------------------
//
// session-scope の loop マーク（`loop_start`/`loop_end`）と
// count-in/pre-roll 宣言区間を `syn.monitoring.session` start で
// 宣言し、gate 種別・pass 構造・位相投影・gate 閉鎖を pin する。
// 120 BPM / 960 PPQN / 48 kHz では 1 tick = 25 frame。

/// 宣言 track 1 件を arm/auto/ready で登録する helper。
fn declare_monitor_track(app: &mut SynvelisApp, track: TrackId) {
    set_decl(
        app,
        &json!({
            "track": track.to_tagged(),
            "arm": "on",
            "monitor": "auto",
            "input_output_ready": true,
        }),
    );
}

/// session json の `segments` 先頭 track を取り出す。
fn first_track_segments(state: &Value) -> &Value {
    state["segments"]
        .as_array()
        .expect("segments")
        .first()
        .expect("track segments")
}

/// Loop session: `loop_start`/`loop_end` 宣言で `GateSpec::Loop`
/// の plan が開始され、`session.gate == "loop"`・loop マーク値・
/// pass ごとの `gate_open` 区間が正直に投影される。
#[test]
fn e8_loop_session_projects_gate_and_pass_segments() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    declare_monitor_track(&mut app, track);

    // loop [240, 480) tick = frame [6000, 12000)、長さ 6000 frame。
    // stop=960 tick = 24000 frame → pass 0/1/2 の 3 回 loop。
    app.op_monitoring_session(&json!({
        "action": "start",
        "transport_start": 0,
        "stop": 960,
        "sample_rate": 48000,
        "loop_start": 240,
        "loop_end": 480,
    }))
    .expect("loop session start");
    transport(&mut app, &json!({"action": "play"}));

    let s = state(&app);
    let session = &s["session"];
    assert_eq!(session["active"], true);
    assert_eq!(session["gate"], "loop");
    assert_eq!(session["loop_start"], 240);
    assert_eq!(session["loop_end"], 480);
    assert_eq!(session["punch_in"], Value::Null);
    assert_eq!(session["phase"], "playing");

    // segments: [0,6000) 閉 → [6000,24000) 開（3 pass 連続で併合）。
    let segs = first_track_segments(&s)["segments"]
        .as_array()
        .expect("segment list");
    assert_eq!(first_track_segments(&s)["truncated"], false);
    let flags: Vec<bool> = segs
        .iter()
        .map(|g| g["gate_open"].as_bool().expect("gate_open"))
        .collect();
    assert_eq!(flags, vec![false, true]);
    assert_eq!(segs[0]["start"], 0);
    assert_eq!(segs[0]["end"], 6000);
    assert_eq!(segs[1]["start"], 6000);
    assert_eq!(segs[1]["end"], 24000);

    // loop 前は gate 閉 → Playback、loop 内 pass では gate 開 → Input。
    transport(&mut app, &json!({"action": "seek", "position": 100}));
    assert_eq!(route_of(&app, &track.to_tagged()), "playback");
    transport(&mut app, &json!({"action": "seek", "position": 300}));
    assert_eq!(route_of(&app, &track.to_tagged()), "input");
    // session 終端付近の tick 位置でも gate は開いたまま。
    transport(&mut app, &json!({"action": "seek", "position": 900}));
    assert_eq!(route_of(&app, &track.to_tagged()), "input");
}

/// `PunchInLoop` session: authored punch が loop 内にあると
/// `GateSpec::PunchInLoop` となり、pass ごとの punch 区間だけが
/// `gate_open` になる。loop 外 punch は `preflight` が拒否する。
#[test]
fn e8_punch_in_loop_session_projects_per_pass_punch() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    declare_monitor_track(&mut app, track);
    // punch [300, 420) は loop [240, 480) の内側。
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 300, "punch_out": 420}),
    );

    app.op_monitoring_session(&json!({
        "action": "start",
        "transport_start": 0,
        "stop": 960,
        "sample_rate": 48000,
        "loop_start": 240,
        "loop_end": 480,
    }))
    .expect("punch-in-loop session start");
    transport(&mut app, &json!({"action": "play"}));

    let s = state(&app);
    let session = &s["session"];
    assert_eq!(session["gate"], "punch_in_loop");
    assert_eq!(session["loop_start"], 240);
    assert_eq!(session["loop_end"], 480);
    assert_eq!(session["punch_in"], 300);
    assert_eq!(session["punch_out"], 420);

    // punch [300,420) tick = frame [7500,10500)。loop pass 長
    // 6000 frame・pass 3 回 → open 区間は pass ごとに
    // [7500,10500) [13500,16500) [19500,22500)。
    let segs = first_track_segments(&s)["segments"]
        .as_array()
        .expect("segment list");
    let open: Vec<(i64, i64)> = segs
        .iter()
        .filter(|g| g["gate_open"] == true)
        .map(|g| (g["start"].as_i64().unwrap(), g["end"].as_i64().unwrap()))
        .collect();
    assert_eq!(
        open,
        vec![(7500, 10500), (13500, 16500), (19500, 22500)],
        "each loop pass must open only the punch range"
    );

    // live route: punch 区間の tick 位置で Input、loop 内でも
    // punch 外（tick 250）では gate 閉 → Playback。
    transport(&mut app, &json!({"action": "seek", "position": 360}));
    assert_eq!(route_of(&app, &track.to_tagged()), "input");
    transport(&mut app, &json!({"action": "seek", "position": 250}));
    assert_eq!(route_of(&app, &track.to_tagged()), "playback");
}

/// loop 宣言 + authored punch が loop 外 → `preflight` が拒否し、
/// session は開始されない（fail-closed — 宣言の矛盾を黙って
/// 解消しない）。
#[test]
fn e8_punch_outside_loop_is_rejected() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    declare_monitor_track(&mut app, track);
    punch(
        &mut app,
        &json!({"action": "set", "punch_in": 600, "punch_out": 700}),
    );
    let err = app
        .op_monitoring_session(&json!({
            "action": "start",
            "transport_start": 0,
            "stop": 960,
            "sample_rate": 48000,
            "loop_start": 240,
            "loop_end": 480,
        }))
        .expect_err("punch outside loop must fail");
    assert!(
        err.message.contains("loop"),
        "unexpected error: {}",
        err.message
    );
    assert_eq!(state(&app)["session"]["active"], false);
}

/// count-in/pre-roll 宣言: session 開始前の transport 位相として
/// 位相投影に反映され、宣言区間では gate が構造上開かない
/// （session frame が負 → `in_session == false` → `gate_open=false`
/// → armed Auto の route は Playback）。
#[test]
fn e8_count_in_pre_roll_phases_keep_gate_closed() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    declare_monitor_track(&mut app, track);

    // pre_roll [-960,-480) → count_in [-480,-240) → transport_start 0。
    app.op_monitoring_session(&json!({
        "action": "start",
        "transport_start": 0,
        "stop": 960,
        "sample_rate": 48000,
        "pre_roll_start": -960,
        "pre_roll_end": -480,
        "count_in_start": -480,
        "count_in_end": -240,
    }))
    .expect("count-in/pre-roll session start");

    let s = state(&app);
    let session = &s["session"];
    assert_eq!(session["active"], true);
    assert_eq!(session["gate"], "normal");
    assert_eq!(session["pre_roll_start"], -960);
    assert_eq!(session["pre_roll_end"], -480);
    assert_eq!(session["count_in_start"], -480);
    assert_eq!(session["count_in_end"], -240);
    // 再生開始位置は宣言区間の先頭（pre_roll_start = -960）。
    assert_eq!(session["position"], -960);

    // pre-roll 区間: phase=pre_roll・position_frame は負・
    // in_session=false（gate は構造上開かない）。
    transport(&mut app, &json!({"action": "play"}));
    let s = state(&app);
    let session = &s["session"];
    assert_eq!(session["transport"], "playing");
    assert_eq!(session["phase"], "pre_roll");
    assert_eq!(session["in_session"], false);
    assert!(session["position_frame"].as_i64().unwrap() < 0);
    // armed Auto + gate 閉 + 非停止相 → Playback（Input にしない）。
    assert_eq!(track_row(&s, &track.to_tagged())["route"], "playback");

    // count-in 区間へ seek: phase=count_in、やはり gate 閉。
    transport(&mut app, &json!({"action": "seek", "position": -300}));
    let s = state(&app);
    assert_eq!(s["session"]["phase"], "count_in");
    assert_eq!(s["session"]["in_session"], false);
    assert_eq!(track_row(&s, &track.to_tagged())["route"], "playback");

    // 宣言区間と transport_start の間の隙間は playing 位相だが
    // 依然 session 外（gate 閉）。
    transport(&mut app, &json!({"action": "seek", "position": -100}));
    let s = state(&app);
    assert_eq!(s["session"]["phase"], "playing");
    assert_eq!(s["session"]["in_session"], false);
    assert_eq!(track_row(&s, &track.to_tagged())["route"], "playback");

    // transport_start 到達で session 内・Normal gate 開 → Input。
    transport(&mut app, &json!({"action": "seek", "position": 0}));
    let s = state(&app);
    assert_eq!(s["session"]["phase"], "playing");
    assert_eq!(s["session"]["in_session"], true);
    assert_eq!(track_row(&s, &track.to_tagged())["route"], "input");

    // pause は位相を Stopped に写像する（宣言区間の表示も止まる）。
    transport(&mut app, &json!({"action": "seek", "position": -300}));
    transport(&mut app, &json!({"action": "pause"}));
    let s = state(&app);
    assert_eq!(s["session"]["transport"], "paused");
    assert_eq!(s["session"]["phase"], "stopped");
}

/// session-scope 宣言の境界検証: `loop_start` が `transport_start`
/// より前（負 session frame）・roll 区間が `transport_start` 以降・
/// 空区間・`pre_roll`/`count_in` の重複・対の片方のみは全て拒否される。
#[test]
fn e8_declaration_boundaries_are_rejected() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    declare_monitor_track(&mut app, track);

    // loop_start < transport_start → 負 session frame を生じるため拒否。
    let err = app
        .op_monitoring_session(&json!({
            "action": "start",
            "transport_start": 100,
            "stop": 960,
            "sample_rate": 48000,
            "loop_start": 50,
            "loop_end": 200,
        }))
        .expect_err("loop_start before transport_start must fail");
    assert!(err.message.contains("loop_start"), "{}", err.message);

    // count_in_end > transport_start → session 開始前位相の
    // 宣言契約違反で拒否。
    let err = app
        .op_monitoring_session(&json!({
            "action": "start",
            "transport_start": 0,
            "stop": 960,
            "sample_rate": 48000,
            "count_in_start": -480,
            "count_in_end": 100,
        }))
        .expect_err("count_in crossing transport_start must fail");
    assert!(err.message.contains("count_in"), "{}", err.message);

    // 空区間（end <= start）も拒否。
    let err = app
        .op_monitoring_session(&json!({
            "action": "start",
            "transport_start": 0,
            "stop": 960,
            "sample_rate": 48000,
            "pre_roll_start": -100,
            "pre_roll_end": -100,
        }))
        .expect_err("empty pre_roll must fail");
    assert!(err.message.contains("pre_roll"), "{}", err.message);

    // pre_roll が count_in に食い込む重複宣言は拒否。
    let err = app
        .op_monitoring_session(&json!({
            "action": "start",
            "transport_start": 0,
            "stop": 960,
            "sample_rate": 48000,
            "pre_roll_start": -960,
            "pre_roll_end": -200,
            "count_in_start": -480,
            "count_in_end": -100,
        }))
        .expect_err("overlapping pre_roll/count_in must fail");
    assert!(err.message.contains("pre_roll"), "{}", err.message);

    // 対の片方のみ → op 層で拒否。
    let err = app
        .op_monitoring_session(&json!({
            "action": "start",
            "transport_start": 0,
            "stop": 960,
            "sample_rate": 48000,
            "loop_start": 240,
        }))
        .expect_err("lone loop_start must fail");
    assert!(err.message.contains("loop_start"), "{}", err.message);

    // 全て拒否されたため session は未開始のまま。
    assert_eq!(state(&app)["session"]["active"], false);
}

/// loop/count-in/pre-roll 宣言は session-scope — project の
/// revision・`project.monitoring` を消費せず、session stop/破棄で
/// 消える（authored punch とは別経路で永続化されない）。
#[test]
fn e8_session_scope_declarations_do_not_touch_project() {
    let (mut app, tracks) = fixture_app();
    let (track, ..) = tracks[0];
    declare_monitor_track(&mut app, track);
    let rev_before = revision_of(&app);

    app.op_monitoring_session(&json!({
        "action": "start",
        "transport_start": 0,
        "stop": 960,
        "sample_rate": 48000,
        "loop_start": 240,
        "loop_end": 480,
        "count_in_start": -480,
        "count_in_end": -240,
    }))
    .expect("session start");
    assert_eq!(
        revision_of(&app),
        rev_before,
        "session start must not consume revision"
    );
    let project = app.workspace().session().project();
    assert!(project.monitoring.punch.punch_in.is_none());
    assert!(project.monitoring.punch.punch_out.is_none());

    app.op_monitoring_session(&json!({"action": "stop"}))
        .expect("session stop");
    let s = state(&app);
    assert_eq!(s["session"]["active"], false);
    assert_eq!(s["session"]["gate"], Value::Null);
}
