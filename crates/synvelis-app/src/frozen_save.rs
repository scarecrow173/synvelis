//! Deferred local save: worker owns only temporary files; the current owner
//! alone can advance HEAD and attach the winner's already frozen sidecars.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};

use ruviform_ui::{ErrorBody, codes};
use serde::Deserialize;
use serde_json::{Value, json};
use synvelis_project::{
    DirectoryBundleStore, Error, FrozenSaveInput, FrozenSaveSnapshot, ProjectId, ProjectRevision,
    store::{FrozenSaveCasError, StagedFrozenSave, StagedFrozenSidecar},
};

use crate::{
    SynvelisApp,
    app::{PLUGIN_DOCKS_SIDECAR, PluginDocksSidecar, VCS_PROJECT_FILE},
    library_jobs::{LIBRARY_JOBS_SIDECAR, LibraryJobsSidecar},
};

const ACTIVE_LIMIT: usize = 2;
const HISTORY_LIMIT: usize = 8;
const COMPANIONS: [&str; 3] = [VCS_PROJECT_FILE, LIBRARY_JOBS_SIDECAR, PLUGIN_DOCKS_SIDECAR];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Begin {
    project_id: String,
    owner_epoch: u64,
    expected_revision: u64,
    retry: Option<Retry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retry {
    job: u64,
    expected_head: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobId {
    job: u64,
}

#[derive(Clone)]
struct Captured {
    version: FrozenSaveSnapshot,
    library: Arc<[u8]>,
    docks: Arc<[u8]>,
}

enum Prepare {
    New(Box<(FrozenSaveInput, LibraryJobsSidecar, PluginDocksSidecar)>),
    Retry(Captured),
}

struct Ready {
    capture: Captured,
    staged: StagedFrozenSave,
    sidecars: [StagedFrozenSidecar; 3],
}

impl Prepare {
    fn run(self, bundle: &str) -> Result<Ready, Error> {
        let store = DirectoryBundleStore::open_existing(bundle)?;
        let capture = match self {
            Self::New(frozen) => {
                let (input, library, docks) = *frozen;
                Captured {
                    version: input.prepare()?,
                    library: serde_json::to_vec(&library)?.into(),
                    docks: serde_json::to_vec(&docks)?.into(),
                }
            }
            Self::Retry(capture) => capture,
        };
        Ok(Ready {
            staged: store.stage_frozen_save(capture.version.clone())?,
            sidecars: [
                store.stage_frozen_sidecar(VCS_PROJECT_FILE, capture.version.bytes())?,
                store.stage_frozen_sidecar(LIBRARY_JOBS_SIDECAR, &capture.library)?,
                store.stage_frozen_sidecar(PLUGIN_DOCKS_SIDECAR, &capture.docks)?,
            ],
            capture,
        })
    }
}

struct Job {
    owner: Arc<u64>,
    bundle: String,
    project: ProjectId,
    revision: ProjectRevision,
    expected: Option<String>,
    worker: Option<Receiver<Result<Ready, Error>>>,
    ready: Option<Ready>,
    retry: Option<Captured>,
    state: Value,
}

impl Job {
    fn in_flight(&self) -> bool {
        self.worker.is_some() || self.ready.is_some()
    }

    fn stopped(&self) -> bool {
        matches!(self.state["state"].as_str(), Some("cancelled" | "retired"))
    }
}

#[derive(Default)]
pub(crate) struct FrozenSaves {
    owner: Arc<u64>,
    next: u64,
    jobs: BTreeMap<u64, Job>,
}

impl FrozenSaves {
    // A retry capture, prepared save, or retired but not yet drained
    // worker may still hold a Project snapshot outside Live/Undo/Saved.
    pub(crate) fn has_pinned_roots(&self) -> bool {
        self.jobs
            .values()
            .any(|job| job.in_flight() || job.retry.is_some())
    }

    pub(crate) fn retire_current_owner(&mut self) {
        self.next = self.next.saturating_add(1);
        self.owner = Arc::new(self.next);
        for j in self.jobs.values_mut() {
            if j.in_flight() && !j.stopped() {
                j.state = json!({ "state": "retired" });
            }
            j.ready = None;
            j.retry = None;
        }
    }

    fn make_room(&mut self) -> bool {
        if self.jobs.values().filter(|job| job.in_flight()).count() >= ACTIVE_LIMIT {
            return false;
        }
        if self.jobs.len() >= HISTORY_LIMIT {
            let oldest = self
                .jobs
                .iter()
                .find_map(|(&id, j)| (!j.in_flight()).then_some(id));
            if let Some(id) = oldest {
                self.jobs.remove(&id);
            }
        }
        self.jobs.len() < HISTORY_LIMIT
    }
}

fn input<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, ErrorBody> {
    serde_json::from_value(params.clone())
        .map_err(|e| ErrorBody::new(codes::INVALID_PARAMS, e.to_string()))
}

fn unknown_job() -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, "unknown frozen save job")
}

fn rejected(state: &str) -> Value {
    json!({ "state": state })
}

impl SynvelisApp {
    pub(crate) fn begin_frozen_save(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let begin: Begin = input(params)?;
        let Some(bundle) = self.bundle_path.clone().filter(|_| self.store.is_some()) else {
            return Ok(rejected("unsupported-store"));
        };
        let controller = self.workspace.session().controller();
        let project = controller.live().project_id;
        let live = controller.live_revision();
        if begin.project_id != project.to_tagged()
            || begin.expected_revision != live.0
            || begin.owner_epoch != *self.frozen_saves.owner
        {
            return Ok(rejected("stale-request"));
        }
        let expected = controller.saved().map(|s| s.head.clone());
        let saved_revision = controller.saved().map(|s| s.revision.0);
        let (prepare, revision) = if let Some(retry) = begin.retry {
            let previous = self
                .frozen_saves
                .jobs
                .get(&retry.job)
                .ok_or_else(unknown_job)?;
            let Some(capture) = previous.retry.clone().filter(|_| {
                Arc::ptr_eq(&previous.owner, &self.frozen_saves.owner)
                    && previous.bundle == bundle
                    && previous.project == project
            }) else {
                return Ok(rejected("retry-unavailable"));
            };
            if expected.as_deref() != Some(retry.expected_head.as_str()) {
                return Ok(rejected("stale-request"));
            }
            let revision = capture.version.revision();
            (Prepare::Retry(capture), revision)
        } else {
            // The ordinary synchronous route keeps its plugin capture. A
            // composed but plugin-free project can still use deferred save.
            if !controller.live().routing.processors.is_empty() {
                return Ok(rejected("unsupported-opaque-plugin-state"));
            }
            let Ok(docks) = self.freeze_plugin_docks() else {
                return Ok(rejected("unsupported-dock-snapshot"));
            };
            let snapshot = controller
                .freeze_save(live)
                .map_err(|e| ErrorBody::new(codes::SERVICE_ERROR, e.to_string()))?;
            let library = Self::freeze_library_jobs(&self.workspace);
            (Prepare::New(Box::new((snapshot, library, docks))), live)
        };
        if saved_revision.is_some_and(|saved| saved >= revision.0) {
            return Ok(rejected("non-advancing"));
        }
        if !self.frozen_saves.make_room() {
            return Ok(rejected("busy"));
        }
        let job =
            self.frozen_saves.next.checked_add(1).ok_or_else(|| {
                ErrorBody::new(codes::UNAVAILABLE, "frozen save job id exhausted")
            })?;
        let worker_bundle = bundle.clone();
        let (sender, worker) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("synvelis-frozen-save".to_owned())
            .spawn(move || {
                let _ = sender.send(prepare.run(&worker_bundle));
            })
            .map_err(|_| ErrorBody::new(codes::UNAVAILABLE, "cannot start frozen save worker"))?;
        self.frozen_saves.next = job;
        self.frozen_saves.jobs.insert(
            job,
            Job {
                owner: Arc::clone(&self.frozen_saves.owner),
                bundle,
                project,
                revision,
                expected,
                worker: Some(worker),
                ready: None,
                retry: None,
                state: rejected("accepted"),
            },
        );
        self.frozen_save_status(&json!({ "job": job }))
    }

    pub(crate) fn frozen_save_status(&self, params: &Value) -> Result<Value, ErrorBody> {
        if params.as_object().is_some_and(serde_json::Map::is_empty) {
            let controller = self.workspace.session().controller();
            return Ok(json!({ "owner_epoch": *self.frozen_saves.owner,
                "project_id": controller.live().project_id.to_tagged(),
                "revision": controller.live_revision().0,
                "saved_head": controller.saved().map(|saved| &saved.head),
                "available": self.store.is_some() && controller.live().routing.processors.is_empty(),
            }));
        }
        let JobId { job } = input(params)?;
        let ticket = self.frozen_saves.jobs.get(&job).ok_or_else(unknown_job)?;
        let controller = self.workspace.session().controller();
        let mut result = ticket.state.clone();
        result["job"] = json!(job);
        result["revision"] = json!(ticket.revision.0);
        result["expected_head"] = json!(ticket.expected);
        if Arc::ptr_eq(&ticket.owner, &self.frozen_saves.owner) {
            result["saved_head"] = json!(controller.saved().map(|s| &s.head));
            result["saved_revision"] = json!(controller.saved().map(|s| s.revision.0));
        }
        Ok(result)
    }

    pub(crate) fn cancel_frozen_save(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let JobId { job } = input(params)?;
        let ticket = self
            .frozen_saves
            .jobs
            .get_mut(&job)
            .ok_or_else(unknown_job)?;
        if ticket.in_flight() && !ticket.stopped() {
            ticket.ready = None;
            ticket.state = rejected("cancelled");
        }
        self.frozen_save_status(params)
    }

    pub(crate) fn poll_frozen_save_jobs(&mut self) {
        // At most one potentially durable completion per cadence. A second
        // pass collects completed workers without touching HEAD.
        let first_ready = self
            .frozen_saves
            .jobs
            .iter()
            .find_map(|(&id, job)| job.ready.is_some().then_some(id));
        if let Some(id) = first_ready {
            self.advance_frozen_save(id);
        }
        let preparing: Vec<_> = self
            .frozen_saves
            .jobs
            .iter()
            .filter_map(|(&id, job)| job.worker.is_some().then_some(id))
            .collect();
        for id in preparing {
            self.advance_frozen_save(id);
        }
    }

    /// Advance one local save job from the App owner, without waiting for its
    /// worker. A host may drive individual completion delivery; the standard
    /// UI cadence uses the same two-transition path. Merely querying status
    /// never advances a job.
    pub fn advance_frozen_save(&mut self, id: u64) {
        if let Some(mut job) = self.frozen_saves.jobs.remove(&id) {
            if let Some(ready) = job.ready.take() {
                self.finish_frozen_save(&mut job, ready);
            } else if let Some(worker) = job.worker.as_ref() {
                let outcome = worker.try_recv();
                if !matches!(outcome, Err(TryRecvError::Empty)) {
                    job.worker = None;
                    if !job.stopped() {
                        if let Ok(Ok(ready)) = outcome {
                            job.state = json!({ "state": "prepared", "snapshot_sha256": ready.capture.version.digest().to_string() });
                            job.ready = Some(ready);
                        } else {
                            job.state = rejected("preparation-failed");
                        }
                    }
                }
            }
            self.frozen_saves.jobs.insert(id, job);
        }
    }

    fn finish_frozen_save(&mut self, job: &mut Job, ready: Ready) {
        let controller = self.workspace.session().controller();
        if !Arc::ptr_eq(&job.owner, &self.frozen_saves.owner)
            || self.bundle_path.as_ref() != Some(&job.bundle)
            || controller.live().project_id != job.project
            || ready.capture.version.project_id() != job.project
            || ready.capture.version.revision() != job.revision
            || ready.staged.snapshot().digest() != ready.capture.version.digest()
            || controller.live_revision().0 < job.revision.0
            || controller
                .saved()
                .is_some_and(|saved| saved.revision.0 >= job.revision.0)
                && controller.saved().map(|saved| &saved.head) == job.expected.as_ref()
        {
            job.state = rejected("retired");
            return;
        }
        let controller_head = controller.saved().map(|s| &s.head);
        if controller_head != job.expected.as_ref() {
            job.state = json!({ "state": "conflict", "expected": job.expected,
                "actual": controller_head });
            job.retry = Some(ready.capture);
            return;
        }
        let Some(store) = self.store.as_mut() else {
            job.state = rejected("retired");
            return;
        };
        let result = store.commit_frozen_save(ready.staged, job.expected.clone(), |store, _| {
            COMPANIONS
                .into_iter()
                .zip(ready.sidecars)
                .map(|(name, sidecar)| {
                    let state = if store.publish_frozen_sidecar(name, sidecar).is_ok() {
                        "published"
                    } else {
                        "failed"
                    };
                    (name, state)
                })
                .collect::<BTreeMap<_, _>>()
        });
        job.state = match result {
            Ok((head, sidecars)) => {
                let digest = head.snapshot().digest().to_string();
                match self.workspace.session_mut().adopt_frozen_head(head) {
                    Ok(saved) => {
                        self.clear_frozen_save_plugin_report();
                        json!({ "state": "durable", "head": saved.head, "snapshot_sha256": digest,
                            "sidecars": sidecars, "plugin_state": "not-captured" })
                    }
                    Err(_) => rejected("reconcile-required"),
                }
            }
            Err(FrozenSaveCasError::Conflict { expected, actual }) => {
                job.retry = Some(ready.capture);
                json!({ "state": "conflict", "expected": expected, "actual": actual })
            }
            Err(FrozenSaveCasError::Busy) => {
                job.retry = Some(ready.capture);
                rejected("head-busy")
            }
            Err(FrozenSaveCasError::BeforeHead(_)) => rejected("before-head-failed"),
            Err(FrozenSaveCasError::DurabilityUnconfirmed(_)) => rejected("durability-unconfirmed"),
        };
    }
}
