//! Production-path real-ABI evidence. These tests are ignored in the ordinary
//! mock lane; `tools/run-sv1047-plugin-catalog-real-abi.mjs` supplies exact
//! pinned RF fixture/runner receipts and runs this filter explicitly.

use super::*;

const PRODUCTION_WAIT: Duration = Duration::from_secs(30);

struct ControlledInput {
    artifact: ExplicitPluginArtifact,
    runner: PathBuf,
    runner_sha256: ArtifactSha256,
}

fn controlled(format: PluginArtifactFormat) -> ControlledInput {
    let prefix = format!("SV1047_RF_{}", format.as_str().to_ascii_uppercase());
    let artifact = PathBuf::from(
        std::env::var_os(format!("{prefix}_MODULE")).expect("controlled module receipt"),
    )
    .canonicalize()
    .unwrap();
    let runner = PathBuf::from(
        std::env::var_os(format!("{prefix}_RUNNER")).expect("controlled runner receipt"),
    )
    .canonicalize()
    .unwrap();
    ControlledInput {
        artifact: ExplicitPluginArtifact {
            format,
            path: artifact,
        },
        runner,
        runner_sha256: ArtifactSha256::new(
            std::env::var(format!("{prefix}_RUNNER_SHA256")).unwrap(),
        )
        .unwrap(),
    }
}

fn production_runtime() -> UiRuntime {
    let vst3 = controlled(VST3);
    let clap = controlled(CLAP);
    let mut runners = PluginScanRunners::default();
    runners
        .provision(VST3, vst3.runner, vst3.runner_sha256)
        .unwrap();
    runners
        .provision(CLAP, clap.runner, clap.runner_sha256)
        .unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("test", "0".to_owned()));
    app.set_plugin_scan_runners(runners);
    let mut rt = UiRuntime::new(DataRegistry::new());
    rt.register_service(AppService::new(app)).unwrap();
    rt
}

fn pump(rt: &mut UiRuntime) {
    assert_eq!(
        call(rt, "syn.window.lifecycle", json!({"event":"tick"})).unwrap()["pumped"],
        true
    );
}

fn catalog_state(rt: &mut UiRuntime) -> Value {
    call(rt, "syn.plugin.catalog.state", json!({})).unwrap()
}

fn start_scan(rt: &mut UiRuntime, artifacts: &[ExplicitPluginArtifact]) -> u64 {
    let selected = artifacts
        .iter()
        .map(|artifact| {
            json!({
                "format": artifact.format.as_str(),
                "path": artifact.path.to_string_lossy(),
            })
        })
        .collect::<Vec<_>>();
    call(rt, "syn.plugin.catalog.scan", json!({"artifacts":selected})).unwrap()["job"]
        .as_u64()
        .unwrap()
}

fn start_confirm(rt: &mut UiRuntime, generation: u64) -> u64 {
    call(
        rt,
        "syn.plugin.catalog.confirm",
        json!({"generation":generation}),
    )
    .unwrap()["job"]
        .as_u64()
        .unwrap()
}

fn is_terminal(event: &Event, job: u64) -> bool {
    matches!(
        event,
        Event::Job {
            job: actual,
            state: JobState::Finished | JobState::Failed | JobState::Cancelled,
            ..
        } if *actual == job
    )
}

fn terminal_state(events: &[Event], job: u64) -> JobState {
    events
        .iter()
        .find_map(|event| match event {
            Event::Job {
                job: actual, state, ..
            } if *actual == job && is_terminal(event, job) => Some(*state),
            _ => None,
        })
        .unwrap_or_else(|| panic!("job {job} terminal missing from {events:?}"))
}

fn drive_job(rt: &mut UiRuntime, job: u64, pump_catalog: bool) -> Vec<Event> {
    let end = Instant::now() + PRODUCTION_WAIT;
    let mut all = Vec::new();
    loop {
        let events = rt.poll(Some(Duration::from_millis(10)));
        let terminal = events.iter().any(|event| is_terminal(event, job));
        all.extend(events);
        if terminal {
            return all;
        }
        if pump_catalog {
            pump(rt);
        }
        assert!(Instant::now() < end, "job {job} did not finish");
    }
}

fn await_progress_detail(rt: &mut UiRuntime, job: u64, detail: &str, pump_catalog: bool) {
    let end = Instant::now() + PRODUCTION_WAIT;
    loop {
        for event in rt.poll(Some(Duration::from_millis(10))) {
            match event {
                Event::Job {
                    job: actual,
                    state: JobState::Progress,
                    detail: actual_detail,
                    ..
                } if actual == job && actual_detail.as_deref() == Some(detail) => return,
                event if is_terminal(&event, job) => {
                    panic!("job {job} finished before progress detail {detail}: {event:?}")
                }
                _ => {}
            }
        }
        if pump_catalog {
            pump(rt);
        }
        assert!(Instant::now() < end, "job {job} detail {detail} missing");
    }
}

fn pump_until_candidate(rt: &mut UiRuntime) -> Value {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        pump(rt);
        let state = catalog_state(rt);
        if !state["candidate"].is_null() {
            return state;
        }
        assert!(
            Instant::now() < end,
            "scan admission did not reserve a candidate"
        );
    }
}

fn scan_one(rt: &mut UiRuntime, input: &ControlledInput) -> (u64, u64) {
    let job = start_scan(rt, std::slice::from_ref(&input.artifact));
    let events = drive_job(rt, job, true);
    assert_eq!(terminal_state(&events, job), JobState::Finished);
    let state = catalog_state(rt);
    let generation = state["candidate"]["generation"].as_u64().unwrap();
    assert!(
        state["candidate"]["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["result"]["state"] == "verified")
    );
    (job, generation)
}

#[test]
#[ignore = "requires exact pinned RF fixture and runner receipts"]
fn controlled_real_abi_production_scan_confirm_commits_verified_catalog() {
    let vst3 = controlled(VST3);
    let clap = controlled(CLAP);
    let mut rt = production_runtime();
    let scan_job = start_scan(&mut rt, &[vst3.artifact.clone(), clap.artifact.clone()]);
    let events = drive_job(&mut rt, scan_job, true);
    assert_eq!(terminal_state(&events, scan_job), JobState::Finished);
    let state = catalog_state(&mut rt);
    let generation = state["candidate"]["generation"].as_u64().unwrap();
    assert_eq!(state["candidate"]["results"].as_array().unwrap().len(), 2);
    assert!(
        state["candidate"]["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["result"]["state"] == "verified")
    );
    assert_eq!(state["entries"].as_array().unwrap().len(), 0);

    let confirm_job = start_confirm(&mut rt, generation);
    let events = drive_job(&mut rt, confirm_job, true);
    assert_eq!(terminal_state(&events, confirm_job), JobState::Finished);
    let state = catalog_state(&mut rt);
    assert_eq!(state["confirmed_generation"], generation);
    assert!(state["candidate"].is_null());
    let entries = state["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 15);
    let ids = entries
        .iter()
        .map(|row| row["class"]["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(ids.contains(&"org.ruviform-test.clap-test-gain"));
    assert!(
        entries
            .iter()
            .any(|row| row["class"]["name"] == "test_editor")
    );
    assert!(
        entries
            .iter()
            .all(|row| row["ticket"]["generation"] == generation)
    );
}

#[test]
#[ignore = "requires exact pinned RF fixture and runner receipts"]
fn controlled_real_abi_production_queued_confirmation_cancel_before_drain_does_not_publish() {
    let vst3 = controlled(VST3);
    let mut rt = production_runtime();
    let (_, generation) = scan_one(&mut rt, &vst3);
    assert_eq!(
        catalog_state(&mut rt)["entries"].as_array().unwrap().len(),
        0
    );

    let confirm_job = start_confirm(&mut rt, generation);
    // No lifecycle tick runs after this op starts. The revalidation receipt
    // is therefore already queued when cancellation is accepted below.
    await_progress_detail(&mut rt, confirm_job, "awaiting catalog commit", false);
    assert_eq!(
        call(&mut rt, "job.cancel", json!({"job":confirm_job})).unwrap()["cancelling"],
        true
    );
    pump(&mut rt);
    let events = drive_job(&mut rt, confirm_job, true);
    assert_eq!(terminal_state(&events, confirm_job), JobState::Cancelled);
    let state = catalog_state(&mut rt);
    assert_eq!(state["confirmed_generation"], Value::Null);
    assert_eq!(state["entries"].as_array().unwrap().len(), 0);
    assert_eq!(state["candidate"]["generation"], generation);
    assert_eq!(
        state["candidate"]["results"][0]["result"]["state"],
        "cancelled"
    );
}

#[test]
#[ignore = "requires exact pinned RF fixture and runner receipts"]
fn controlled_real_abi_production_queued_scan_cancel_before_drain_does_not_capture() {
    let vst3 = controlled(VST3);
    let mut rt = production_runtime();
    let scan_job = start_scan(&mut rt, std::slice::from_ref(&vst3.artifact));
    let admitted = pump_until_candidate(&mut rt);
    let generation = admitted["candidate"]["generation"].as_u64().unwrap();
    // Admission was the last UI drain. The successful scan packet is queued
    // before this cancel, but no capture pump has run yet.
    await_progress_detail(&mut rt, scan_job, "awaiting catalog capture", false);
    assert_eq!(
        call(&mut rt, "job.cancel", json!({"job":scan_job})).unwrap()["cancelling"],
        true
    );
    pump(&mut rt);
    let events = drive_job(&mut rt, scan_job, true);
    assert_eq!(terminal_state(&events, scan_job), JobState::Cancelled);
    let state = catalog_state(&mut rt);
    assert_eq!(state["candidate"]["generation"], generation);
    assert_eq!(
        state["candidate"]["results"][0]["result"]["state"],
        "cancelled"
    );
    assert_eq!(state["entries"].as_array().unwrap().len(), 0);
}

#[test]
#[ignore = "requires exact pinned RF fixture and runner receipts"]
fn controlled_real_abi_production_replaced_generation_wins_over_late_prior_scan() {
    let vst3 = controlled(VST3);
    let clap = controlled(CLAP);
    let mut rt = production_runtime();
    let first_job = start_scan(&mut rt, std::slice::from_ref(&vst3.artifact));
    let admitted = pump_until_candidate(&mut rt);
    let first_generation = admitted["candidate"]["generation"].as_u64().unwrap();
    await_progress_detail(&mut rt, first_job, "awaiting catalog capture", false);

    let second_job = start_scan(&mut rt, std::slice::from_ref(&clap.artifact));
    let first_events = drive_job(&mut rt, first_job, false);
    assert_eq!(
        terminal_state(&first_events, first_job),
        JobState::Cancelled
    );
    let second_events = drive_job(&mut rt, second_job, true);
    assert_eq!(
        terminal_state(&second_events, second_job),
        JobState::Finished
    );
    let state = catalog_state(&mut rt);
    let second_generation = state["candidate"]["generation"].as_u64().unwrap();
    assert!(second_generation > first_generation);
    assert_eq!(
        state["candidate"]["results"][0]["result"]["state"],
        "verified"
    );

    let confirm_job = start_confirm(&mut rt, second_generation);
    let events = drive_job(&mut rt, confirm_job, true);
    assert_eq!(terminal_state(&events, confirm_job), JobState::Finished);
    let state = catalog_state(&mut rt);
    assert_eq!(state["confirmed_generation"], second_generation);
    assert_eq!(state["entries"].as_array().unwrap().len(), 7);
    assert!(
        state["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["ticket"]["generation"] == second_generation)
    );
}
