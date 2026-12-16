//! #297: closed fake worker. The controller, permits and output queue stay
//! in-process. No transport, plugin loading, key material or automatic fallback.
use super::{
    DriveOutcome, FRAMES, InMemoryArtifactStore, JobContext, JobFailureReason, JobOrchestrator,
    MasterDemands, RecipeKey, RenderExecution, RenderExecutor, RenderJobState, RenderSelection,
    StaticPolicies, StaticSettings, SubmitOutcome, artifact_count, cpu_grants, intent_for,
    job_recipe_key, project_r1, quality, selection, wav_output,
};
use ruviform_exec::CancellationToken;
use std::cell::RefCell;
use std::rc::Rc;
use synvelis_render::{
    artifact::manifest::{AccessClass, ArtifactTrust},
    recipe::{RenderRecipeV1, recipe_record},
    render_job::BackendRequirement,
};

/// The authority owns this immutable grant, never the worker. The selection
/// includes a pinned locator, source digests, boundary, time range and project.
/// A real transport would send only opaque references, not this local evidence.
#[derive(Clone, PartialEq)]
struct Permit {
    owner: u64,
    worker: u64,
    requester: u64,
    selection: RenderSelection,
    recipe: RecipeKey,
    expires: u64,
    request: u64,
    generation: u64,
    capability_epoch: u64,
    assets: Vec<String>,
    license_scope: Option<(u64, RecipeKey)>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    None,
    MissingGrant,
    Expired,
    Revoked,
    NoAsset,
    NoLicense,
    MissingPlugin,
    Offline,
    StaleCapability,
    WrongWorker,
    WrongRequester,
    WrongOwner,
    SwappedSnapshot,
    WrongRecipe,
    LateResponse,
    RevokedDuringRender,
    Partial,
    AlteredPcm,
    Cancelled,
    ExplicitRetry,
}

#[derive(Default)]
struct Authority {
    grant: Option<Permit>,
    claimed: Vec<(u64, u64)>,
    accepted: Vec<(u64, u64)>,
    runs: usize,
}

impl Authority {
    fn valid(&self, request: &Permit, tick: u64) -> bool {
        let Some(grant) = &self.grant else {
            return false;
        };
        request == grant
            && tick < grant.expires
            && grant.owner == 1
            && grant.worker == 2
            && grant.requester == 3
    }

    fn claim(&mut self, request: &Permit, tick: u64) -> bool {
        let id = (request.request, request.generation);
        if !self.valid(request, tick) || self.claimed.contains(&id) {
            return false;
        }
        self.claimed.push(id);
        true
    }

    fn accept(&mut self, response: &Permit, tick: u64) -> bool {
        let id = (response.request, response.generation);
        if !self.valid(response, tick) || !self.claimed.contains(&id) || self.accepted.contains(&id)
        {
            return false;
        }
        self.accepted.push(id);
        true
    }
}

fn deny(reason: JobFailureReason) -> RenderExecution {
    RenderExecution::Failed {
        reason,
        detail: "fake worker unavailable".into(),
    }
}

struct Fixture {
    auth: Rc<RefCell<Authority>>,
    fault: Fault,
}
impl RenderExecutor for Fixture {
    fn backend_requirement(&self) -> BackendRequirement {
        // Local fake only. No remote-consent bit is granted to the product.
        BackendRequirement::Cpu
    }

    fn render(
        &mut self,
        job: &JobContext<'_>,
        recipe: &RenderRecipeV1,
        cancel: &CancellationToken,
    ) -> RenderExecution {
        let mut authority = self.auth.borrow_mut();
        let Some(mut request) = authority.grant.clone() else {
            return deny(JobFailureReason::RemoteConsentDenied);
        };
        if cancel.is_cancelled() {
            return RenderExecution::Cancelled;
        }
        let Ok(key) = recipe.key() else {
            return deny(JobFailureReason::UnknownDependency);
        };
        if key != request.recipe
            || job.recipe.key().ok() != Some(key)
            || !recipe_record(recipe, key).is_ok_and(|record| record.verify().is_ok())
            || &request.selection.snapshot != job.snapshot
            || request.selection.demands.as_slice() != std::slice::from_ref(job.demand)
        {
            return deny(JobFailureReason::UnknownDependency);
        }
        match self.fault {
            Fault::WrongWorker => request.worker = 1,
            Fault::WrongRequester => request.requester = 2,
            Fault::WrongOwner => request.owner = 3,
            Fault::Revoked => authority.grant = None,
            Fault::NoAsset => request.assets.clear(),
            Fault::NoLicense => request.license_scope = None,
            Fault::MissingPlugin => return deny(JobFailureReason::PluginMissing),
            Fault::StaleCapability => request.capability_epoch += 1,
            Fault::Offline => return deny(JobFailureReason::Unsupported),
            _ => (),
        }
        if !job
            .snapshot
            .project
            .sources
            .values()
            .all(|src| request.assets.contains(&src.content_digest))
        {
            return deny(JobFailureReason::SourceUnavailable);
        }
        if request.license_scope != Some((request.worker, key)) {
            return deny(JobFailureReason::AuthDenied);
        }
        if !authority.claim(&request, 10) {
            return deny(JobFailureReason::AuthDenied);
        }
        assert!(!authority.claim(&request, 10), "double claim");
        authority.runs += 1;
        if self.fault == Fault::ExplicitRetry && authority.runs == 1 {
            return deny(JobFailureReason::WorkerFailure);
        }
        let RenderExecution::Output(mut audio) = wav_output(FRAMES) else {
            unreachable!()
        };
        match self.fault {
            Fault::LateResponse => request.generation -= 1,
            Fault::RevokedDuringRender => authority.grant = None,
            Fault::Partial => audio.blob.truncate(64),
            Fault::AlteredPcm => audio.blob[44] ^= 1,
            _ => (),
        }
        if cancel.is_cancelled() || !authority.accept(&request, 11) {
            return deny(JobFailureReason::AuthDenied);
        }
        assert!(!authority.accept(&request, 11), "replayed completion");
        // The worker's evidence alone cannot certify output. An independent
        // decoded sample oracle runs through the real RCP-02 verifier.
        audio.expect_pcm = Some(Box::new(|planes| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(ch, plane)| {
                    plane.len() == usize::try_from(FRAMES).unwrap()
                        && plane.iter().enumerate().all(|(i, s)| {
                            let code = i16::try_from((3 * i + 11 * ch) % 97).unwrap();
                            s.to_bits() == (f32::from(code) * 100.0 / 32768.0).to_bits()
                        })
                })
        }));
        audio.trust = Some(ArtifactTrust {
            principal: "worker-2".into(),
            acl: AccessClass::Read,
            expires_at: Some(request.expires),
            revoked: false,
            share_verified: false,
        });
        RenderExecution::Output(audio)
    }
}

/// Only the coordinator issues a permit, and only after recipe resolution.
/// No untrusted worker response can select a project, commit, or target.
fn run(fault: Fault) -> (usize, usize, RenderJobState) {
    let project = project_r1();
    let target = selection(&project, "sha256:0123456789abcdef");
    let intent = intent_for(target.clone());
    let auth = Rc::new(RefCell::new(Authority::default()));
    let mut executor = Fixture {
        auth: auth.clone(),
        fault,
    };
    let mut store = InMemoryArtifactStore::new();
    let settings = StaticSettings(quality());
    let policy = StaticPolicies::default();
    let mut jobs = JobOrchestrator::new(
        &mut store,
        &mut executor,
        &settings,
        &policy,
        &MasterDemands,
        None,
        None,
        None,
        cpu_grants(),
    );
    let SubmitOutcome::Accepted {
        key,
        coalesced: false,
    } = jobs.submit(&intent)
    else {
        panic!("fixture was not admitted")
    };
    assert!(
        matches!(jobs.submit(&intent),SubmitOutcome::Accepted{key:duplicate,coalesced:true} if duplicate==key)
    );
    let recipe = job_recipe_key(&jobs, &key);
    assert_eq!(key.recipe_keys, vec![recipe]);
    let locator = key.snapshot_locator.clone();
    let mut grant = Permit {
        owner: 1,
        worker: 2,
        requester: 3,
        selection: target.clone(),
        recipe,
        expires: 20,
        request: 71,
        generation: 2,
        capability_epoch: 1,
        assets: vec![super::sha(0xA1)],
        license_scope: Some((2, recipe)),
    };
    match fault {
        Fault::Expired => grant.expires = 10,
        Fault::SwappedSnapshot => grant.selection = selection(&project, "sha256:bad"),
        Fault::WrongRecipe => {
            grant.recipe = RecipeKey(super::ContentDigest::sha256(b"unrelated recipe"));
        }
        _ => (),
    }
    if fault != Fault::MissingGrant {
        auth.borrow_mut().grant = Some(grant);
    }
    if fault == Fault::Cancelled {
        assert!(jobs.cancel(&key));
    }
    let initial = jobs.drive(&key);
    if fault == Fault::ExplicitRetry {
        assert_eq!(initial, DriveOutcome::Pending);
        let mut a = auth.borrow_mut();
        let old = a.grant.clone().unwrap();
        a.grant.as_mut().unwrap().generation += 1;
        assert!(
            !a.accept(&old, 11),
            "late completion reached new generation"
        );
        drop(a);
        assert!(jobs.retry(&key));
        assert_eq!(jobs.drive(&key), DriveOutcome::Terminal);
    }
    assert_eq!(jobs.job_keys().as_slice(), std::slice::from_ref(&key));
    assert_eq!(key.snapshot_locator, locator);
    assert_eq!(key.snapshot_digest, target.snapshot.identity.digest);
    assert_eq!(intent.selection, target);
    assert_eq!(project, target.snapshot.project);
    let state = jobs.job(&key).unwrap().state;
    drop(jobs);
    let runs = auth.borrow().runs;
    (runs, artifact_count(&store, &recipe), state)
}

#[test]
fn rcp_remote_01_denied_before_pcm_without_live_scoped_grant() {
    for fault in [
        Fault::MissingGrant,
        Fault::Expired,
        Fault::Revoked,
        Fault::NoAsset,
        Fault::NoLicense,
        Fault::WrongRequester,
        Fault::WrongWorker,
        Fault::WrongOwner,
        Fault::MissingPlugin,
        Fault::Offline,
        Fault::StaleCapability,
        Fault::SwappedSnapshot,
        Fault::WrongRecipe,
    ] {
        let (runs, count, state) = run(fault);
        assert_eq!((runs, count), (0, 0), "{fault:?}");
        assert_ne!(state, RenderJobState::Published, "{fault:?}");
    }
}

#[test]
fn rcp_remote_02_validated_artifact_only_after_exact_independent_pcm_and_live_authority() {
    assert_eq!(run(Fault::None), (1, 1, RenderJobState::Published));
    for fault in [
        Fault::Partial,
        Fault::AlteredPcm,
        Fault::RevokedDuringRender,
        Fault::LateResponse,
    ] {
        let (runs, count, state) = run(fault);
        assert_eq!((runs, count), (1, 0), "{fault:?}");
        assert_ne!(state, RenderJobState::Published, "{fault:?}");
    }
}

#[test]
fn rcp_remote_03_cancel_replay_explicit_retry_and_generation_fence() {
    assert_eq!(run(Fault::Cancelled), (0, 0, RenderJobState::Cancelled));
    assert_eq!(run(Fault::ExplicitRetry), (2, 1, RenderJobState::Published));
}
