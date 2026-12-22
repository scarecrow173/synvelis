use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, OwnedPluginDescriptor, sha256_hex};
use ruviform_plugin_host::ArtifactScanReport;
use ruviform_ui::ipc::{ErrorBody, Event, JobState, codes};
use ruviform_ui::{CallOutcome, DataRegistry, JobSpec, OpInfo, Service, ServiceContext, UiRuntime};
use serde_json::{Value, json};

use super::{ScanJobEnd, ScanJobPoll, ScanJobStartError, ScanJobs};
use crate::plugin_catalog::scanner::ApprovedScanGrant;
use crate::plugin_catalog::{PluginCatalog, ScanAdapters, ScanObservation, ScanStatus, ScanTicket};
use crate::plugin_registry::{ExplicitPluginArtifact, PluginArtifactFormat};

const BYTES: &[u8] = b"controlled catalog job data; not a binary";
const RUNNER: &[u8] = b"test runner build identity";
const FORMAT: PluginArtifactFormat = PluginArtifactFormat::Vst3;
const WAIT: Duration = Duration::from_secs(3);
const MOCK_APP: &str = "test.approved-catalog-job";
const OPS: &[OpInfo] = &[OpInfo {
    name: MOCK_APP,
    summary: "run exactly the grant preapproved in this Rust test (no inputs)",
}];
static SERIAL: AtomicU64 = AtomicU64::new(0);

#[cfg(any(target_os = "linux", windows))]
mod controlled_real_abi;

struct Fixture {
    root: PathBuf,
    artifact: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = synvelis_test_support::test_tmp_dir()
            .canonicalize()
            .unwrap()
            .join(format!(
                "syn-catalog-job-{}-{epoch}-{serial}",
                std::process::id()
            ));
        std::fs::create_dir(&root).unwrap();
        let artifact = root.join("selected-test-data");
        std::fs::write(&artifact, BYTES).unwrap();
        Self { root, artifact }
    }

    fn grant(&self) -> ApprovedScanGrant {
        ApprovedScanGrant::new(
            FORMAT,
            self.artifact.clone(),
            digest(BYTES),
            self.root.join("unused-pinned-runner"),
            digest(RUNNER),
        )
        .unwrap()
    }

    fn begin(&self, catalog: &mut PluginCatalog) -> ScanTicket {
        let now = Instant::now();
        catalog
            .begin(
                vec![select(&self.artifact)],
                &ScanAdapters {
                    vst3: Some(self.grant().adapter_revision()),
                    clap: None,
                },
                now,
                now + WAIT * 3,
            )
            .unwrap()
            .remove(0)
    }

    fn seed_prior(&self, catalog: &mut PluginCatalog) {
        let old = self.root.join("last-good");
        std::fs::write(&old, b"previous selection").unwrap();
        let now = Instant::now();
        let ticket = catalog
            .begin(
                vec![select(&old)],
                &ScanAdapters {
                    vst3: Some("previous-approved-build".to_owned()),
                    clap: None,
                },
                now,
                now + WAIT,
            )
            .unwrap()
            .remove(0);
        catalog
            .complete(
                &ticket,
                ScanObservation::Verified {
                    digest: digest(b"previous selection"),
                    adapter_rev: "previous-approved-build".to_owned(),
                    descriptors: vec![row("last-good")],
                },
                Instant::now(),
            )
            .unwrap();
        catalog.confirm(ticket.generation()).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn select(path: &Path) -> ExplicitPluginArtifact {
    ExplicitPluginArtifact {
        format: FORMAT,
        path: path.to_owned(),
    }
}

fn digest(bytes: &[u8]) -> ArtifactSha256 {
    ArtifactSha256::new(sha256_hex(bytes)).unwrap()
}

fn row(id: &str) -> OwnedPluginDescriptor {
    OwnedPluginDescriptor {
        id: id.to_owned(),
        name: "controlled class".to_owned(),
        ..OwnedPluginDescriptor::default()
    }
}

fn report() -> ArtifactScanReport {
    ArtifactScanReport {
        artifact_sha256: digest(BYTES),
        adapter_identity: AdapterIdentity::new("vst3").unwrap(),
        runner_sha256: digest(RUNNER),
        descriptors: vec![row("verified-class")],
    }
}

// This service is compiled only in tests and can issue precisely the one
// job supplied by trusted Rust setup. IPC does not construct its approval.
struct TestAuthority(Option<JobSpec>);

impl Service for TestAuthority {
    fn ops(&self) -> &'static [OpInfo] {
        OPS
    }

    fn call(
        &mut self,
        op: &str,
        params: &Value,
        _: &mut ServiceContext<'_>,
    ) -> Result<CallOutcome, ErrorBody> {
        if op != MOCK_APP || params != &json!({}) {
            return Err(ErrorBody::new(
                codes::INVALID_PARAMS,
                "no request inputs are permitted here",
            ));
        }
        self.0
            .take()
            .map(CallOutcome::Job)
            .ok_or_else(|| ErrorBody::new(codes::UNAVAILABLE, "approval already consumed"))
    }
}

fn runtime(spec: JobSpec) -> UiRuntime {
    let mut rt = UiRuntime::new(DataRegistry::new());
    rt.register_service(TestAuthority(Some(spec))).unwrap();
    rt
}

fn call(rt: &mut UiRuntime, op: &str, params: Value) -> Result<Value, ErrorBody> {
    rt.dispatch_op("test", op, params)
        .into_iter()
        .find_map(|e| match e {
            Event::Result {
                ok: true,
                data: Some(body),
                ..
            } => Some(Ok(body)),
            Event::Result {
                ok: false,
                error: Some(error),
                ..
            } => Some(Err(error)),
            _ => None,
        })
        .expect("one result")
}

fn start(rt: &mut UiRuntime) -> u64 {
    call(rt, MOCK_APP, json!({})).unwrap()["job"]
        .as_u64()
        .unwrap()
}

fn await_terminal(rt: &mut UiRuntime, id: u64, expected: JobState) -> Option<Value> {
    await_terminal_by(rt, id, expected, Instant::now() + WAIT)
}

fn await_terminal_by(
    rt: &mut UiRuntime,
    id: u64,
    expected: JobState,
    deadline: Instant,
) -> Option<Value> {
    while Instant::now() < deadline {
        for event in rt.poll(Some(Duration::from_millis(10))) {
            if let Event::Job {
                job, state, data, ..
            } = event
                && job == id
                && matches!(
                    state,
                    JobState::Finished | JobState::Cancelled | JobState::Failed
                )
            {
                assert_eq!(state, expected);
                return data;
            }
        }
    }
    panic!("test job did not terminate");
}

#[test]
fn trusted_runtime_job_receipt_is_explicit_and_does_not_apply_metadata() {
    let fixture = Fixture::new();
    let mut catalog = PluginCatalog::default();
    fixture.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let ticket = fixture.begin(&mut catalog);
    let mut jobs = ScanJobs::default();
    let spec = jobs
        .prepare_using(&mut catalog, &ticket, fixture.grant(), |plan, flag| {
            plan.run_using(flag, |_, runner_hash, launch, _, _| {
                assert_eq!(runner_hash, &digest(RUNNER));
                assert_eq!(launch.artifact_sha256(), &digest(BYTES));
                assert_eq!(launch.adapter_identity().as_str(), FORMAT.as_str());
                Ok(report())
            })
        })
        .unwrap();
    assert!(matches!(
        jobs.prepare(&mut catalog, &ticket, fixture.grant()),
        Err(ScanJobStartError::InFlight)
    ));
    assert!(matches!(jobs.poll(&catalog), ScanJobPoll::Pending));

    let mut rt = runtime(spec);
    assert_eq!(
        call(&mut rt, MOCK_APP, json!({"path":"/not/authorized"}))
            .unwrap_err()
            .code,
        codes::INVALID_PARAMS
    );
    let id = start(&mut rt);
    assert_eq!(
        call(&mut rt, MOCK_APP, json!({})).unwrap_err().code,
        codes::UNAVAILABLE
    );
    assert_eq!(
        await_terminal(&mut rt, id, JobState::Finished),
        Some(json!({"generation": ticket.generation(), "terminal_ready": true}))
    );
    let ScanJobPoll::Terminal(Ok(pending)) = jobs.poll(&catalog) else {
        panic!("the one approved exact receipt must be delivered");
    };
    let (observed_ticket, outcome) = pending.into_parts();
    assert_eq!(observed_ticket, ticket);
    assert_eq!(catalog.status(&ticket), Some(&ScanStatus::Pending));
    assert_eq!(catalog.entries(), prior.as_slice());
    assert!(matches!(jobs.poll(&catalog), ScanJobPoll::Idle));
    assert!(matches!(
        jobs.prepare(&mut catalog, &ticket, fixture.grant()),
        Err(ScanJobStartError::Preparation(_))
    ));

    // Opt-in owner work outside the UI runtime. Receiving the receipt did
    // not publish; only the existing trusted confirmation changes metadata.
    catalog
        .complete(&ticket, outcome.unwrap(), Instant::now())
        .unwrap();
    assert_eq!(catalog.entries(), prior.as_slice());
    catalog.confirm(ticket.generation()).unwrap();
    assert_eq!(catalog.entries()[0].descriptor.id, "verified-class");
}

#[test]
fn runtime_job_cancel_reaches_the_running_scan_flag() {
    let fixture = Fixture::new();
    let mut catalog = PluginCatalog::default();
    fixture.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let ticket = fixture.begin(&mut catalog);
    let mut jobs = ScanJobs::default();
    let (entered, received) = channel();
    let spec = jobs
        .prepare_using(&mut catalog, &ticket, fixture.grant(), move |plan, flag| {
            plan.run_using(flag, move |_, _, _, _, stopped| {
                entered.send(()).unwrap();
                let end = Instant::now() + WAIT;
                while !stopped.load(Ordering::Acquire) {
                    assert!(
                        Instant::now() < end,
                        "job.cancel did not reach the scan flag"
                    );
                    thread::sleep(Duration::from_millis(1));
                }
                // Even a nominally successful delayed answer must be discarded.
                Ok(report())
            })
        })
        .unwrap();
    let mut rt = runtime(spec);
    let id = start(&mut rt);
    received.recv_timeout(WAIT).unwrap();
    assert_eq!(
        call(&mut rt, "job.cancel", json!({"job":id})).unwrap()["cancelling"].as_bool(),
        Some(true)
    );
    assert_eq!(await_terminal(&mut rt, id, JobState::Cancelled), None);
    assert!(matches!(
        jobs.poll(&catalog),
        ScanJobPoll::Terminal(Err(ScanJobEnd::Cancelled))
    ));
    assert_eq!(catalog.entries(), prior.as_slice());
}

#[test]
fn queued_reply_cannot_survive_replaced_generation_or_owner_cancel() {
    let fixture = Fixture::new();
    for replace in [true, false] {
        let mut catalog = PluginCatalog::default();
        fixture.seed_prior(&mut catalog);
        let prior = catalog.entries().to_vec();
        let ticket = fixture.begin(&mut catalog);
        let mut jobs = ScanJobs::default();
        let spec = jobs
            .prepare_using(&mut catalog, &ticket, fixture.grant(), |plan, flag| {
                plan.run_using(flag, |_, _, _, _, _| Ok(report()))
            })
            .unwrap();
        let mut rt = runtime(spec);
        let id = start(&mut rt);
        assert!(await_terminal(&mut rt, id, JobState::Finished).is_some());
        let expected = if replace {
            let next = fixture.begin(&mut catalog);
            assert_ne!(next.generation(), ticket.generation());
            ScanJobEnd::Stale
        } else {
            assert!(!jobs.cancel(ticket.generation() + 1));
            assert!(jobs.cancel(ticket.generation()));
            assert!(!jobs.cancel(ticket.generation()));
            ScanJobEnd::Cancelled
        };
        assert!(
            matches!(jobs.poll(&catalog), ScanJobPoll::Terminal(Err(actual)) if actual == expected)
        );
        assert!(matches!(jobs.poll(&catalog), ScanJobPoll::Idle));
        assert_eq!(catalog.entries(), prior.as_slice());
    }
}

#[test]
fn original_deadline_retires_active_slot_before_late_reply() {
    let fixture = Fixture::new();
    let mut catalog = PluginCatalog::default();
    fixture.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let ticket = fixture.begin(&mut catalog);
    let mut jobs = ScanJobs::default();
    let (release, latch) = channel();
    let (entered, received) = channel();
    let spec = jobs
        .prepare_using(&mut catalog, &ticket, fixture.grant(), move |plan, flag| {
            plan.run_using(flag, move |_, _, _, _, _| {
                entered.send(()).unwrap();
                latch.recv_timeout(WAIT).unwrap();
                Ok(report())
            })
        })
        .unwrap();
    let mut rt = runtime(spec);
    let id = start(&mut rt);
    received.recv_timeout(WAIT).unwrap();
    let absolute = jobs.active.as_ref().unwrap().deadline;
    assert!(matches!(
        jobs.poll_with(&catalog, || absolute),
        ScanJobPoll::Pending
    ));
    assert!(matches!(
        jobs.prepare(&mut catalog, &ticket, fixture.grant()),
        Err(ScanJobStartError::InFlight)
    ));
    release.send(()).unwrap();
    assert_eq!(await_terminal(&mut rt, id, JobState::Cancelled), None);
    assert!(matches!(
        jobs.poll_with(&catalog, || absolute),
        ScanJobPoll::Terminal(Err(ScanJobEnd::TimedOut))
    ));
    assert_eq!(catalog.entries(), prior.as_slice());
}

#[test]
fn dropped_job_spec_releases_slot_without_a_fake_completion() {
    let fixture = Fixture::new();
    let mut catalog = PluginCatalog::default();
    let ticket = fixture.begin(&mut catalog);
    let mut jobs = ScanJobs::default();
    let spec = jobs
        .prepare(&mut catalog, &ticket, fixture.grant())
        .unwrap();
    drop(spec);
    assert!(matches!(
        jobs.poll(&catalog),
        ScanJobPoll::Terminal(Err(ScanJobEnd::WorkerLost))
    ));
    assert!(matches!(jobs.poll(&catalog), ScanJobPoll::Idle));
    assert_eq!(catalog.status(&ticket), Some(&ScanStatus::Pending));
    assert_eq!(catalog.entries(), []);
}

#[test]
fn dropping_the_owner_before_dispatch_stops_the_approved_job_before_scan() {
    let fixture = Fixture::new();
    let mut catalog = PluginCatalog::default();
    let ticket = fixture.begin(&mut catalog);
    let mut jobs = ScanJobs::default();
    let spec = jobs
        .prepare_using(&mut catalog, &ticket, fixture.grant(), |plan, flag| {
            plan.run_using(flag, |_, _, _, _, _| {
                panic!("retired owner may not reach the scanner")
            })
        })
        .unwrap();
    drop(jobs);
    let mut rt = runtime(spec);
    let id = start(&mut rt);
    assert_eq!(await_terminal(&mut rt, id, JobState::Cancelled), None);
    assert_eq!(catalog.entries(), []);
}

#[test]
fn scan_cancellation_relay_does_not_spawn_after_observed_cancellation() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let owner_cancelled = Arc::new(AtomicBool::new(true));
    assert!(
        super::scan_cancellation_relay(&owner_cancelled, || false)
            .expect("owner cancellation never needs a relay")
            .is_none()
    );

    let runtime_cancelled = Arc::new(AtomicBool::new(false));
    assert!(
        super::scan_cancellation_relay(&runtime_cancelled, || true)
            .expect("runtime cancellation never needs a relay")
            .is_none()
    );
    assert!(runtime_cancelled.load(Ordering::Acquire));
}

#[test]
fn terminal_packet_checks_the_runtime_token_when_the_owner_drains_it() {
    for cancel_after_enqueue in [false, true] {
        let (tx, rx) = channel();
        let (release, latch) = channel();
        let spec = JobSpec::new("catalog-receipt-probe", move |ctx| {
            tx.send(super::RuntimePacket::for_job(42_u64, ctx)).unwrap();
            latch.recv_timeout(WAIT).unwrap();
            ctx.check_cancel()?;
            Ok(json!({}))
        });
        let mut rt = runtime(spec);
        let id = start(&mut rt);
        let packet = rx.recv_timeout(WAIT).unwrap();
        if cancel_after_enqueue {
            assert_eq!(
                call(&mut rt, "job.cancel", json!({"job":id})).unwrap()["cancelling"],
                true
            );
        }
        assert_eq!(packet.into_live(), (!cancel_after_enqueue).then_some(42));
        release.send(()).unwrap();
        let expected = if cancel_after_enqueue {
            JobState::Cancelled
        } else {
            JobState::Finished
        };
        let _ = await_terminal(&mut rt, id, expected);
    }
}
