//! Real Git diverged endpoints, one Project writer, independent headless view queries.

#[path = "../../synvelis-project/tests/fixtures/vcs-w06/mod.rs"]
mod fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fixture::{BASS, LEAD, PinnedPlan, Temp, trio, writer};
use ruviform_ui::dock::DockTarget;
use synvelis_library::{GitVcsConfig, GitVcsProvider};
use synvelis_project::diff::ComparisonDomain::Arrangement;
use synvelis_project::merge::{
    ConflictSelection, MergeConflict, ResolveOutcome, ResolveServices, apply_resolution,
};
use synvelis_project::vcs::write::{
    CommitIdentity, CommitIntent, CommitOutcome, StageApproval, StageHead, StageOutcome, StagePath,
    StagePathRole, StagePlanIntent, SyncOutcome, SyncRequest, VcsWriteProvider,
};
use synvelis_project::vcs::{
    ProjectPath, ProjectRelativePath, ProjectScope, RevisionSelector, VcsCancel, VcsHistoryAdapter,
    VcsHistoryBackend, VcsReadProvider, WorkspaceInfo,
};
use synvelis_project::{
    DirectoryApplyJournal, DirectoryBundleStore, Project, ProjectRevision, ProjectStore,
    SCHEMA_VERSION, SnapshotCancel, SnapshotEnvelope,
};
use synvelis_workspace::vcs_ui::{EndpointRequest, PinSide, VcsSession};
use synvelis_workspace::{FakeWindowHost, ProjectSession, ViewType, WorkspaceManager};

const FILE: &str = "proj/session.json";

fn git(repo: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "Git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn text(repo: &Path, args: &[&str]) -> String {
    String::from_utf8(git(repo, args)).unwrap().trim().into()
}

fn initialize(repo: &Path) {
    fs::create_dir(repo).unwrap();
    git(
        repo,
        &["init", "--initial-branch=main", "--object-format=sha1"],
    );
    for (key, value) in [
        ("user.name", "W06 Fixture"),
        ("user.email", "fixture@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.hooksPath", ".git/hooks-w06"),
    ] {
        git(repo, &["config", key, value]);
    }
    fs::create_dir_all(repo.join("proj")).unwrap();
}

fn setup_commit(repo: &Path, project: &Project) -> String {
    fs::write(
        repo.join(FILE),
        serde_json::to_vec(&SnapshotEnvelope {
            schema_version: SCHEMA_VERSION,
            project_id: project.project_id,
            revision: ProjectRevision(0),
            project: project.clone(),
        })
        .unwrap(),
    )
    .unwrap();
    git(repo, &["add", "--", FILE]);
    git(repo, &["commit", "-m", "fixture endpoint"]);
    text(repo, &["rev-parse", "HEAD"])
}

fn provider(repo: &Path) -> GitVcsProvider {
    GitVcsProvider::open(&GitVcsConfig {
        root: repo.to_owned(),
        project_root: Some("proj".into()),
        blob_root: None,
        max_blob_bytes: 1_048_576,
        max_history_page: 32,
    })
    .unwrap()
}

fn info(repo: &Path) -> WorkspaceInfo {
    GitVcsProvider::detect_workspace(
        &ProjectPath::new(repo.join("proj").to_string_lossy().into_owned()).unwrap(),
    )
    .unwrap()
}

fn stage_and_commit(repo: &Path, provider: &GitVcsProvider, revision: ProjectRevision) -> String {
    let cancel = VcsCancel::new();
    let status = provider
        .working_status(&ProjectScope::root(), &cancel)
        .unwrap();
    let parent = StageHead::Commit(text(repo, &["rev-parse", "HEAD"]));
    let approval = StageApproval {
        ticket: "w06-composition-approval".into(),
    };
    let stage = provider.apply_stage(
        &StagePlanIntent {
            scope: ProjectScope::new("proj").unwrap(),
            expected_head: parent.clone(),
            expected_index_generation: status.index_generation,
            expected_project_revision: revision,
            approval: approval.clone(),
            paths: vec![StagePath {
                path: ProjectRelativePath::new(FILE).unwrap(),
                role: StagePathRole::ProjectDocument,
            }],
        },
        revision,
        &cancel,
    );
    assert_eq!(stage.outcome, StageOutcome::Staged);
    assert_eq!(text(repo, &["diff", "--cached", "--name-only"]), FILE);
    let identity = CommitIdentity {
        name: "W06 Fixture".into(),
        email: "fixture@example.invalid".into(),
        unix_seconds: 1_740_000_001,
        offset_minutes: 0,
    };
    let intent = CommitIntent {
        repository_id: info(repo).repository_id,
        branch: "refs/heads/main".into(),
        expected_head: parent.clone(),
        parent,
        index_tree_oid: text(repo, &["write-tree"]),
        expected_index_generation: provider
            .resolve_staged_snapshot(&cancel)
            .unwrap()
            .index_generation,
        author: identity.clone(),
        committer: identity,
        message: "Publish controlled resolution\n".into(),
        approval,
    };
    let receipt = provider.commit(&intent, &cancel);
    assert_eq!(receipt.outcome, CommitOutcome::Committed);
    let head = text(repo, &["rev-parse", "refs/heads/main"]);
    assert_eq!(receipt.commit_oid.as_deref(), Some(head.as_str()));
    head
}

struct Integrated {
    temp: Temp,
    repo: PathBuf,
    head: String,
    snapshot: synvelis_project::ImmutableSnapshot,
}

fn assert_views(
    ws: &mut WorkspaceManager<FakeWindowHost>,
    backend: &dyn VcsHistoryBackend,
    head: &str,
) {
    let a = ws.create_window("A", 800, 600).unwrap();
    let b = ws.create_window("B", 800, 600).unwrap();
    let ids = [a, b].map(|w| {
        ws.spawn_view(ViewType::VcsHistory, "History", DockTarget::Window(w))
            .unwrap()
    });
    assert_ne!(ids[0], ids[1]);
    let cancel = VcsCancel::new();
    ws.with_vcs(|views, session| {
        let ctx = VcsSession {
            backend: Some(backend),
            controller: session.controller(),
            store: None,
            blobs: None,
        };
        for id in ids {
            views.refresh_history(id, &ctx, None, &cancel).unwrap();
            views
                .pin_endpoint(
                    id,
                    &ctx,
                    PinSide::Before,
                    &EndpointRequest::Node { index: 0 },
                    &cancel,
                )
                .unwrap();
            views
                .pin_endpoint(id, &ctx, PinSide::After, &EndpointRequest::Live, &cancel)
                .unwrap();
            let view = views.get(id).unwrap();
            assert_eq!(view.nodes[0].revision.commit_oid, head);
            for selected in [&view.before, &view.after] {
                let project = selected.as_ref().unwrap().snapshot.projection.project();
                assert_eq!(project.tracks[&LEAD].name, "remote lead");
                assert_eq!(project.tracks[&BASS].name, "remote bass");
            }
        }
    });
}

fn diverge(repo: &Path, [base, ours, theirs]: [&Project; 3]) -> [String; 3] {
    let ancestor = setup_commit(repo, base);
    let local = setup_commit(repo, ours);
    git(repo, &["switch", "-c", "theirs", &ancestor]);
    let other = setup_commit(repo, theirs);
    git(repo, &["switch", "main"]);
    assert_eq!(text(repo, &["merge-base", &local, &other]), ancestor);
    assert_eq!(
        text(
            repo,
            &["rev-list", "--left-right", "--count", "main...theirs"]
        ),
        "1\t1"
    );
    [ancestor, local, other]
}

fn integrate(check_views: bool) -> Integrated {
    let temp = Temp::new();
    let repo = temp.0.join("repository");
    initialize(&repo);
    let [base, ours, theirs] = trio();
    let [ancestor, local, other] = diverge(&repo, [&base, &ours, &theirs]);
    let writer_port = provider(&repo);
    let backend = VcsHistoryAdapter::new(provider(&repo), &info(&repo), FILE).unwrap();
    let cancel = VcsCancel::new();
    let fixed = |oid: &str| {
        writer_port
            .resolve_fixed_revision(&RevisionSelector::Expr(oid.into()), &cancel)
            .unwrap()
    };
    let snapshots = [&ancestor, &local, &other].map(|oid| {
        backend
            .resolve_committed(&fixed(oid), &SnapshotCancel::new())
            .unwrap()
    });
    let plan = PinnedPlan::new(snapshots, &[Arrangement]);
    assert!(matches!(
        plan.plan.conflicts(),
        [MergeConflict::BothModified(_)]
    ));
    let intent = plan.intent(ConflictSelection::Theirs).unwrap();
    let mut ws = WorkspaceManager::new(
        FakeWindowHost::default(),
        ProjectSession::new(writer(&ours)),
    );
    let mut store = DirectoryBundleStore::create(temp.0.join("bundle")).unwrap();
    ws.session_mut().controller_mut().save(&mut store).unwrap();
    let saved_before = store.head().unwrap();
    let before_index = fs::read(repo.join(".git/index")).unwrap();
    let before_file = fs::read(repo.join(FILE)).unwrap();
    let receipt = ws.session_mut().apply_merge_resolution(
        &intent,
        &ResolveServices {
            plans: &plan,
            assets: None,
        },
        &mut DirectoryApplyJournal::new(temp.0.join("journal")),
        &SnapshotCancel::new(),
    );
    assert_eq!(receipt.outcome, ResolveOutcome::Applied);
    assert_eq!(text(&repo, &["rev-parse", "HEAD"]), local);
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), before_index);
    assert_eq!(fs::read(repo.join(FILE)).unwrap(), before_file);
    assert_eq!(store.head().unwrap(), saved_before);
    assert_eq!(ws.session().revision(), ProjectRevision(1));
    assert_eq!(ws.session().project(), &theirs);
    assert_eq!(ws.session().engine().graph_builds(), 1);
    assert_eq!(
        ws.session().engine().last_built_revision(),
        ProjectRevision(1)
    );
    ws.session_mut().controller_mut().save(&mut store).unwrap();
    let mut reloaded = writer(&ours);
    reloaded.load(&store).unwrap();
    assert_eq!(reloaded.live(), &theirs);

    // The production Controlled Apply does not write Git. This test-only bridge
    // selects the saved bundle bytes; Stage and Commit remain product calls.
    let saved_bytes = store
        .read_snapshot(&store.head().unwrap().unwrap())
        .unwrap();
    fs::write(repo.join(FILE), &saved_bytes).unwrap();
    let head = stage_and_commit(&repo, &writer_port, ProjectRevision(1));
    assert_eq!(
        git(&repo, &["show", &format!("{head}:{FILE}")]),
        saved_bytes
    );
    assert_eq!(
        text(&repo, &["rev-list", "--parents", "-n", "1", &head]),
        format!("{head} {local}")
    );
    assert_eq!(text(&repo, &["rev-parse", "refs/heads/theirs"]), other);
    assert_eq!(text(&repo, &["status", "--porcelain"]), "");

    if check_views {
        assert_views(&mut ws, &backend, &head);
    }
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &ours);
    assert!(!ws.session_mut().undo().unwrap());
    assert_eq!(text(&repo, &["rev-parse", "HEAD"]), head);
    let snapshot = backend
        .resolve_committed(&fixed(&head), &SnapshotCancel::new())
        .unwrap();
    assert_eq!(
        snapshot.identity.digest,
        synvelis_project::ContentDigest::sha256(&saved_bytes)
    );
    Integrated {
        temp,
        repo,
        head,
        snapshot,
    }
}

#[test]
fn vcsw_e2e_04_and_06_diverged_apply_save_commit_and_query() {
    let _ = integrate(true);
}

#[test]
fn vcsw_rcp_01_commit_render_contract_composition() {
    let integrated = integrate(false);
    let repo = &integrated.repo;
    let head = &integrated.head;
    let raw = git(repo, &["cat-file", "commit", head]);
    let remote = integrated.temp.0.join("remote.git");
    git(repo, &["init", "--bare", remote.to_str().unwrap()]);
    git(repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
    git(repo, &["push", "origin", "HEAD^:refs/heads/main"]);
    let hooks = remote.join("w06-hooks");
    fs::create_dir(&hooks).unwrap();
    git(
        &remote,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let hook = hooks.join("pre-receive");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let provider = provider(repo);
    let cancel = VcsCancel::new();
    let approved = provider
        .preview_sync(
            &SyncRequest {
                remote: "origin".into(),
                branch: "refs/heads/main".into(),
                local_oid: head.clone(),
            },
            &cancel,
        )
        .unwrap()
        .approve(&StageApproval {
            ticket: "fixture approval".into(),
        })
        .unwrap();
    let failed_push = provider.push_sync(approved, &cancel);
    assert_eq!(failed_push.outcome, SyncOutcome::Rejected);
    assert_eq!(
        text(&remote, &["rev-parse", "refs/heads/main"]),
        text(repo, &["rev-parse", "HEAD^"])
    );
    render_case::verify(head, &integrated.snapshot, failed_push.outcome);
    assert_eq!(text(repo, &["rev-parse", "HEAD"]), *head);
    assert_eq!(git(repo, &["cat-file", "commit", head]), raw);
}

#[test]
fn rcp_br06_late_commit_attach_keeps_fixed_git_authority() {
    let integrated = integrate(false);
    render_case::verify_late(&integrated);
}

mod rt_case {
    use std::alloc::System;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
    use synvelis_project::{
        ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState,
        AutomationTimeScope, BeatPoint, ControlOwner, InMemoryApplyJournal, ParamMapping,
        ParameterRole, ParameterTargetId, ProjectOp, ValueKind,
    };
    use synvelis_workspace::{AutomationMode, ControlSession, WriteArm};

    use super::fixture::{PinnedPlan, capture};
    use super::{
        Arrangement, ConflictSelection, ProjectRevision, ProjectSession, ResolveOutcome,
        ResolveServices, SnapshotCancel, Temp, apply_resolution, fs, initialize, provider,
        setup_commit, stage_and_commit, trio, writer,
    };

    #[global_allocator]
    static ALLOC: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

    struct PendingGate<'a> {
        journal: InMemoryApplyJournal,
        entered: &'a AtomicBool,
        release: &'a AtomicBool,
    }

    impl ApplyJournal for PendingGate<'_> {
        fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
            self.journal.load(key)
        }

        fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
            let pending = matches!(record.state, ApplyJournalState::Pending);
            self.journal.store(record)?;
            if pending {
                let deadline = Instant::now() + Duration::from_secs(20);
                self.entered.store(true, Ordering::Release);
                while !self.release.load(Ordering::Acquire) {
                    if Instant::now() >= deadline {
                        return Err(ApplyJournalError::Io("RT gate timed out".into()));
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
            Ok(())
        }
    }

    fn armed_session() -> (ProjectSession, ParameterTargetId) {
        let [base, ..] = trio();
        let mut session = ProjectSession::new(writer(&base));
        session
            .apply(
                ProjectOp::AddParameterTarget {
                    name: "w06-take".into(),
                    owner: ControlOwner::Track(super::LEAD),
                    role: ParameterRole::Generic,
                    time_scope: AutomationTimeScope::ProjectMusical,
                    kind: ValueKind::Continuous,
                    mapping: ParamMapping::Linear,
                    capability: None,
                    base: 0.5,
                },
                session.revision(),
            )
            .unwrap();
        let parameter = *session
            .project()
            .control
            .targets
            .keys()
            .find(|id| synvelis_project::is_issuable_raw(id.raw()))
            .unwrap();
        session
            .apply(
                ProjectOp::AddAutomationLane { target: parameter },
                session.revision(),
            )
            .unwrap();
        let lane = *session.project().control.lanes.keys().last().unwrap();
        session
            .control_with(|control, project| control.bind_write_lane(project, parameter, lane))
            .unwrap();
        session
            .control_with(|control, project| {
                control.set_mode(project, parameter, AutomationMode::Write)
            })
            .unwrap();
        session
            .control_with(|control, project| control.set_arm(project, parameter, WriteArm::Armed))
            .unwrap();
        session.control_mut().set_record_enabled(true);
        session.control_with(ControlSession::transport_play);
        let revision = session.revision();
        session
            .control_with(|control, project| control.record_start(project, revision))
            .unwrap();
        (session, parameter)
    }

    fn install_commit_gate(repo: &std::path::Path) {
        let hooks = repo.join(".git/hooks-w06");
        fs::create_dir(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        fs::write(
            &hook,
            r#"#!/bin/sh
touch .git/entered
n=0
while test "$n" -lt 200; do
    test ! -f .git/release || exit 0
    n=$((n+1))
    sleep 0.1
done
exit 1
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn rt_vcsw_fault_06_active_record_ingress() {
        const CHILD: &str = "SYNVELIS_W06_RT_ONLY";
        if std::env::var_os(CHILD).is_none() {
            let child = super::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "rt_case::rt_vcsw_fault_06_active_record_ingress",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                child.status.success(),
                "{}{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            return;
        }
        let temp = Temp::new();
        let repo = temp.0.join("repo");
        initialize(&repo);
        let [base, ours, theirs] = trio();
        setup_commit(&repo, &base);
        fs::write(repo.join(super::FILE), b"pending Git write\n").unwrap();
        install_commit_gate(&repo);
        let plan = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
        let intent = plan.intent(ConflictSelection::Theirs).unwrap();
        let (mut rt_session, parameter) = armed_session();
        let event = |session: &mut ProjectSession, i| {
            session
                .control_mut()
                .record_event_rt(parameter, BeatPoint::new(i, 1).unwrap(), 0.75)
                .unwrap();
        };
        event(&mut rt_session, 0);
        let entered = AtomicBool::new(false);
        let release = AtomicBool::new(false);
        let writes = provider(&repo);
        thread::scope(|scope| {
            let commit = scope.spawn(|| stage_and_commit(&repo, &writes, ProjectRevision(0)));
            let apply = scope.spawn(|| {
                let mut controller = writer(&ours);
                let mut journal = PendingGate {
                    journal: InMemoryApplyJournal::new(),
                    entered: &entered,
                    release: &release,
                };
                let receipt = apply_resolution(
                    &mut controller,
                    &intent,
                    &ResolveServices {
                        plans: &plan,
                        assets: None,
                    },
                    &mut journal,
                    &SnapshotCancel::new(),
                );
                assert_eq!(receipt.outcome, ResolveOutcome::Applied);
                assert_eq!(controller.live(), &theirs);
            });
            let deadline = Instant::now() + Duration::from_secs(15);
            while !entered.load(Ordering::Acquire) || !repo.join(".git/entered").is_file() {
                assert!(
                    Instant::now() < deadline,
                    "non-RT operations never reached both gates"
                );
                thread::sleep(Duration::from_millis(10));
            }
            // The global allocator sees only RT work while both control operations are gated.
            let region = Region::new(ALLOC);
            let start = Instant::now();
            for i in 1..=64 {
                event(&mut rt_session, i);
            }
            let elapsed = start.elapsed();
            let delta = region.change();
            release.store(true, Ordering::Release);
            fs::write(repo.join(".git/release"), b"").unwrap();
            let head = commit.join().unwrap();
            apply.join().unwrap();
            assert_eq!(super::text(&repo, &["rev-parse", "HEAD"]), head);
            assert_eq!(delta.allocations, 0);
            assert_eq!(delta.reallocations, 0);
            assert_eq!(delta.deallocations, 0);
            assert!(
                elapsed < Duration::from_secs(1),
                "RT ingress blocked while both writers were held"
            );
        });
        let drained = rt_session.control_with(ControlSession::drain_record_events);
        assert_eq!(drained.accepted, 65);
        assert_eq!(drained.rejected_total, 0);
    }
}

mod render_case {
    use std::collections::BTreeSet;

    use synvelis_project::render_input::resolve_render_project;
    use synvelis_project::vcs::write::SyncOutcome;
    use synvelis_project::{ContentDigest, ImmutableSnapshot, Project, ProjectId};
    use synvelis_render::artifact::manifest::{
        ArtifactReproducibility, CodecClass, CodecDescriptor,
    };
    use synvelis_render::artifact::publish::PublishExpectation;
    use synvelis_render::artifact::store::{ArtifactStore, InMemoryArtifactStore};
    use synvelis_render::policy::{
        CommitEvent, CommitReceipt, ExternalReceipt, InertReason, LocalGrants, PolicyPatch,
        PolicyResolver, RenderSettingsRef, RenderTrigger, ScopeDemandResolver, TriggerEvent,
        TriggerOutcome, TriggerReport,
    };
    use synvelis_render::recipe::{
        ClockDependency, DenormalMode, FrameInterval, PcmFormat, RenderBoundary, RenderPrecision,
        RenderRecipeV1, RendererProfile,
    };
    use synvelis_render::render_job::{
        BackendRequirement, EntrySurface, GatewayActionRef, JobContext, JobFailureReason,
        JobOrchestrator, JobPurpose, PinnedSnapshot, ReceiptKind, RenderDemand, RenderExecution,
        RenderExecutor, RenderJobState, RenderQualityInputs, RenderSettingsProbe, RenderedOutput,
        TemporalQuality,
    };

    const RATE: u32 = 48_000;
    const FRAMES: u32 = 64;
    const CHANNELS: u16 = 2;

    struct Ports;

    impl RenderSettingsProbe for Ports {
        fn resolve(&self, _: &RenderSettingsRef) -> Option<RenderQualityInputs> {
            Some(RenderQualityInputs {
                sample_rate_hz: RATE,
                channels: u32::from(CHANNELS),
                format: PcmFormat::F32,
                temporal: TemporalQuality {
                    preroll_frames: 0,
                    warmup_frames: 0,
                    tail_frames: 0,
                    lookahead_frames: 0,
                    pdc_frames: 0,
                    clock: ClockDependency::None,
                    loop_region: None,
                    seek_boundaries: vec![],
                },
                renderer: RendererProfile {
                    renderer_id: "w06-fixture".into(),
                    renderer_version: "1".into(),
                    compatibility_profile: ContentDigest::sha256(b"w06-render-fixture"),
                    precision: RenderPrecision::F32,
                    backend: "offline".into(),
                    seed: 0,
                    denormal_mode: DenormalMode::Preserve,
                },
            })
        }
    }

    impl PolicyResolver for Ports {
        fn declared(&self, _: ProjectId) -> Option<PolicyPatch> {
            Some(PolicyPatch {
                triggers: Some(BTreeSet::from([RenderTrigger::OnCommit])),
                ..PolicyPatch::default()
            })
        }

        fn local_override(&self) -> Option<PolicyPatch> {
            None
        }
    }

    impl ScopeDemandResolver for Ports {
        fn demands(&self, project: &Project, _: &JobPurpose) -> Vec<RenderDemand> {
            let resolved = resolve_render_project(project, None).unwrap();
            vec![RenderDemand {
                boundary: RenderBoundary::master(&resolved.project).unwrap(),
                interval: FrameInterval::new(0, u64::from(FRAMES)).unwrap(),
            }]
        }
    }

    struct Executor {
        fail: bool,
        runs: usize,
        blob: Vec<u8>,
    }

    fn wav() -> Vec<u8> {
        let block = CHANNELS * 2;
        let size = FRAMES * u32::from(block);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(36 + size).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&CHANNELS.to_le_bytes());
        bytes.extend_from_slice(&RATE.to_le_bytes());
        bytes.extend_from_slice(&(RATE * u32::from(block)).to_le_bytes());
        bytes.extend_from_slice(&block.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&size.to_le_bytes());
        for _ in 0..FRAMES {
            bytes.extend_from_slice(&513_i16.to_le_bytes());
            bytes.extend_from_slice(&(-513_i16).to_le_bytes());
        }
        bytes
    }

    impl RenderExecutor for Executor {
        fn backend_requirement(&self) -> BackendRequirement {
            BackendRequirement::Cpu
        }

        fn render(
            &mut self,
            _: &JobContext<'_>,
            _: &RenderRecipeV1,
            _: &ruviform_exec::CancellationToken,
        ) -> RenderExecution {
            self.runs += 1;
            if self.fail {
                return RenderExecution::Failed {
                    reason: JobFailureReason::WorkerFailure,
                    detail: "fixture render failed".into(),
                };
            }
            RenderExecution::Output(Box::new(RenderedOutput {
                blob: self.blob.clone(),
                codec: CodecDescriptor {
                    container: "wav".into(),
                    codec: "pcm".into(),
                    class: CodecClass::Lossless,
                },
                expect: PublishExpectation {
                    frame_count: u64::from(FRAMES),
                    sample_rate_hz: RATE,
                    channels: u32::from(CHANNELS),
                    codec: "pcm".into(),
                    container: "wav".into(),
                },
                expect_pcm: None,
                cut_frames: 0,
                latency_frames: 0,
                reproducibility: ArtifactReproducibility::BitExactCertified,
                trust: None,
            }))
        }
    }

    fn report(event: CommitEvent) -> TriggerReport {
        TriggerReport {
            event: TriggerEvent::Commit(event),
            entry: EntrySurface::HeadlessCli,
            action: GatewayActionRef("action.render".into()),
            grant: None,
        }
    }

    fn pinned(snapshot: &ImmutableSnapshot) -> PinnedSnapshot {
        PinnedSnapshot {
            identity: snapshot.identity.clone(),
            project: snapshot.projection.project().clone(),
        }
    }

    fn committed(locator: &str, snapshot: &ImmutableSnapshot) -> TriggerReport {
        report(CommitEvent::Committed(Box::new(CommitReceipt {
            commit_locator: locator.to_owned(),
            snapshot: pinned(snapshot),
        })))
    }

    // A real second commit moves HEAD while the first render is still
    // queued. The master parameter forces different recipe identity.
    fn advance_head(integrated: &super::Integrated) -> (String, ImmutableSnapshot) {
        use synvelis_project::vcs::{
            RevisionSelector, VcsCancel, VcsHistoryAdapter, VcsHistoryBackend, VcsReadProvider,
        };
        use synvelis_project::{
            MASTER_FADER_RAW, ParameterTargetId, ProjectRevision, SCHEMA_VERSION, SnapshotCancel,
            SnapshotEnvelope,
        };

        let repo = &integrated.repo;
        let mut project = integrated.snapshot.projection.project().clone();
        project
            .control
            .targets
            .get_mut(&ParameterTargetId::new(MASTER_FADER_RAW))
            .unwrap()
            .base = 0.25;
        project.validate_references().unwrap();
        let bytes = serde_json::to_vec(&SnapshotEnvelope {
            schema_version: SCHEMA_VERSION,
            project_id: project.project_id,
            revision: ProjectRevision(2),
            project,
        })
        .unwrap();
        super::fs::write(repo.join(super::FILE), &bytes).unwrap();
        let provider = super::provider(repo);
        let head = super::stage_and_commit(repo, &provider, ProjectRevision(2));
        let fixed = provider
            .resolve_fixed_revision(&RevisionSelector::Expr(head.clone()), &VcsCancel::new())
            .unwrap();
        let adapter =
            VcsHistoryAdapter::new(super::provider(repo), &super::info(repo), super::FILE).unwrap();
        let snapshot = adapter
            .resolve_committed(&fixed, &SnapshotCancel::new())
            .unwrap();
        assert_eq!(snapshot.identity.digest, ContentDigest::sha256(&bytes));
        assert_ne!(
            snapshot.identity.digest,
            integrated.snapshot.identity.digest
        );
        (head, snapshot)
    }

    fn assert_late_artifacts(
        store: &mut InMemoryArtifactStore,
        old: (
            &str,
            &ImmutableSnapshot,
            synvelis_render::artifact::manifest::RenderArtifactId,
        ),
        new: (
            &str,
            &ImmutableSnapshot,
            synvelis_render::artifact::manifest::RenderArtifactId,
        ),
        fixture_bytes: &[u8],
    ) {
        use synvelis_render::artifact::gc::{GcPolicy, sweep};
        use synvelis_render::artifact::manifest::decode_manifest;
        use synvelis_render::artifact::store::ArtifactReference;

        let (c, c_pin, c_artifact) = old;
        let (d, d_pin, d_artifact) = new;
        assert_ne!(c_artifact, d_artifact);
        for (head, snapshot, artifact, other) in
            [(c, c_pin, c_artifact, d), (d, d_pin, d_artifact, c)]
        {
            let digest = snapshot.identity.digest;
            let entries = store.external_manifests(head, &digest).unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].artifact, artifact);
            assert!(store.external_manifests(other, &digest).unwrap().is_empty());
            let bytes = store.read_manifest(&artifact).unwrap().unwrap();
            let manifest = decode_manifest(&bytes).unwrap();
            assert_eq!(manifest.snapshot.as_ref(), Some(&snapshot.identity));
            assert_eq!(
                manifest.content_digest,
                ContentDigest::sha256(fixture_bytes)
            );
            assert_eq!(
                store.read_blob(&manifest.content_digest).unwrap().unwrap(),
                fixture_bytes
            );
        }
        let gc = GcPolicy { grace_ticks: 0 };
        assert!(
            sweep(store, &gc)
                .unwrap()
                .kept_reachable
                .contains(&c_artifact)
        );
        let comparison = ArtifactReference::ComparisonSession {
            session_id: "fixed-C-compare".into(),
        };
        let playback = ArtifactReference::PlaybackLease {
            lease_id: "fixed-C-reader".into(),
        };
        store
            .attach_reference(&c_artifact, comparison.clone())
            .unwrap();
        store
            .attach_reference(&c_artifact, playback.clone())
            .unwrap();
        store.release_reference(&c_artifact, &comparison).unwrap();
        store
            .detach_external_manifest(c, &c_pin.identity.digest, &c_artifact)
            .unwrap();
        assert!(
            sweep(store, &gc)
                .unwrap()
                .kept_reachable
                .contains(&c_artifact)
        );
        store.release_reference(&c_artifact, &playback).unwrap();
        let collected = sweep(store, &gc).unwrap();
        assert!(collected.collected.contains(&c_artifact));
        assert!(collected.kept_reachable.contains(&d_artifact));
        assert!(store.read_manifest(&c_artifact).unwrap().is_none());
        // Distinct recipes may point at equal bytes; collection of C
        // must not delete D's still-reachable content-addressed blob.
        assert_eq!(
            store
                .read_blob(&ContentDigest::sha256(fixture_bytes))
                .unwrap()
                .unwrap(),
            fixture_bytes
        );
    }

    #[allow(
        clippy::too_many_lines,
        reason = "single ordered C-to-D Git and render transaction oracle"
    )]
    pub(super) fn verify_late(integrated: &super::Integrated) {
        use synvelis_render::policy::RoutedTrigger;
        use synvelis_render::render_job::{DriveOutcome, SubmitOutcome};

        let (repo, c, c_pin) = (&integrated.repo, &integrated.head, &integrated.snapshot);
        let c_object = super::git(repo, &["cat-file", "commit", c]);
        let c_file = super::git(repo, &["show", &format!("{c}:{}", super::FILE)]);
        assert_eq!(c_pin.identity.digest, ContentDigest::sha256(&c_file));
        // A real fixture file feeds the existing injected executor. This
        // is artifact/attachment integration, not production DSP evidence.
        let wav_file = integrated.temp.0.join("late-output.wav");
        super::fs::write(&wav_file, wav()).unwrap();
        let fixture_bytes = super::fs::read(&wav_file).unwrap();
        let mut artifacts = InMemoryArtifactStore::new();
        let mut executor = Executor {
            fail: false,
            runs: 0,
            blob: fixture_bytes.clone(),
        };
        let mut job = JobOrchestrator::new(
            &mut artifacts,
            &mut executor,
            &Ports,
            &Ports,
            &Ports,
            None,
            None,
            None,
            LocalGrants::cpu_only(),
        );
        let RoutedTrigger::Job(c_intent) = job.route(&committed(c, c_pin)) else {
            panic!("Can queue fixed C");
        };
        let SubmitOutcome::Accepted {
            key: c_key,
            coalesced: false,
        } = job.submit(&c_intent)
        else {
            panic!("C queued once");
        };
        assert_eq!(job.job(&c_key).unwrap().state, RenderJobState::Queue);

        let (d, d_pin) = advance_head(integrated);
        let d_object = super::git(repo, &["cat-file", "commit", &d]);
        let d_index = super::fs::read(repo.join(".git/index")).unwrap();
        let d_file = super::fs::read(repo.join(super::FILE)).unwrap();
        assert_eq!(super::text(repo, &["rev-parse", "HEAD^"]), *c);
        assert_ne!(d, *c);
        for mismatched in [committed(&d, c_pin), committed(c, &d_pin)] {
            assert!(matches!(
                job.handle(&mismatched),
                TriggerOutcome::Inert {
                    reason: InertReason::NoLawfulPin
                }
            ));
        }
        assert_eq!(job.job_keys(), vec![c_key.clone()]);
        let mut direct = c_intent.clone();
        direct.external_manifests.push(d.clone());
        assert!(matches!(
            job.submit(&direct),
            SubmitOutcome::Rejected {
                reason: JobFailureReason::InvalidSelection,
                ..
            }
        ));
        assert_eq!(job.drive(&c_key), DriveOutcome::Terminal);
        assert_eq!(job.job(&c_key).unwrap().state, RenderJobState::Published);
        let c_artifact = *job.job(&c_key).unwrap().artifacts.iter().next().unwrap();
        assert_eq!(job.job(&c_key).unwrap().artifacts.len(), 1);
        // A late direct retry cannot smuggle a new locator into a
        // terminal coalesced job. The same lawful receipt stays idempotent.
        assert!(matches!(
            job.submit(&direct),
            SubmitOutcome::Rejected {
                reason: JobFailureReason::InvalidSelection,
                ..
            }
        ));
        assert!(matches!(
            job.handle(&committed(c, c_pin)),
            TriggerOutcome::Job {
                coalesced: true,
                ..
            }
        ));
        let TriggerOutcome::Job {
            key: d_key,
            coalesced: false,
        } = job.handle(&committed(&d, &d_pin))
        else {
            panic!("D must render independently");
        };
        assert_ne!(c_key.recipe_keys, d_key.recipe_keys);
        assert_eq!(job.job(&d_key).unwrap().state, RenderJobState::Published);
        assert_eq!(job.job(&d_key).unwrap().artifacts.len(), 1);
        let d_artifact = *job.job(&d_key).unwrap().artifacts.iter().next().unwrap();
        drop(job);
        assert_eq!(executor.runs, 2);
        assert_late_artifacts(
            &mut artifacts,
            (c, c_pin, c_artifact),
            (&d, &d_pin, d_artifact),
            &fixture_bytes,
        );
        assert_eq!(super::git(repo, &["cat-file", "commit", c]), c_object);
        assert_eq!(
            super::git(repo, &["show", &format!("{c}:{}", super::FILE)]),
            c_file
        );
        assert_eq!(super::git(repo, &["cat-file", "commit", &d]), d_object);
        assert_eq!(super::text(repo, &["rev-parse", "HEAD"]), d);
        assert_eq!(super::fs::read(repo.join(".git/index")).unwrap(), d_index);
        assert_eq!(super::fs::read(repo.join(super::FILE)).unwrap(), d_file);
        assert_eq!(super::fs::read(wav_file).unwrap(), fixture_bytes);
    }

    pub(super) fn verify(head: &str, snapshot: &ImmutableSnapshot, push: SyncOutcome) {
        let pin = PinnedSnapshot {
            identity: snapshot.identity.clone(),
            project: snapshot.projection.project().clone(),
        };
        for fail in [false, true] {
            let mut artifacts = InMemoryArtifactStore::new();
            let mut executor = Executor {
                fail,
                runs: 0,
                blob: wav(),
            };
            let mut job = JobOrchestrator::new(
                &mut artifacts,
                &mut executor,
                &Ports,
                &Ports,
                &Ports,
                None,
                None,
                None,
                LocalGrants::cpu_only(),
            );
            assert!(matches!(
                job.handle(&report(CommitEvent::Unsupported {
                    reason: "read-only provider".into()
                })),
                TriggerOutcome::Unsupported {
                    capability: "vcs-commit",
                    ..
                }
            ));
            assert!(matches!(
                job.handle(&report(CommitEvent::PushFailed {
                    commit_locator: head.into(),
                    detail: format!("{push:?}"),
                })),
                TriggerOutcome::Inert {
                    reason: InertReason::ExternalFailed
                }
            ));
            assert_eq!(job.job_keys().len(), 0);
            assert_eq!(job.receipts(), []);
            assert!(matches!(
                job.external_receipts(),
                [ExternalReceipt::CommitUnsupported { .. }, ExternalReceipt::CommitPushFailed { commit_locator, .. }]
                    if commit_locator == head
            ));

            let outcome = job.handle(&report(CommitEvent::Committed(Box::new(CommitReceipt {
                commit_locator: head.into(),
                snapshot: pin.clone(),
            }))));
            let TriggerOutcome::Job { key, .. } = outcome else {
                panic!("no OnCommit job: {outcome:?}");
            };
            if fail {
                assert!(job.job_receipts(&key).iter().any(|receipt| matches!(
                    &receipt.kind,
                    ReceiptKind::BoundaryFailed { failure, .. }
                        if failure.reason == JobFailureReason::WorkerFailure
                )));
                assert!(matches!(
                    job.external_receipts().last(),
                    Some(ExternalReceipt::CommitPushFailed { .. })
                ));
            } else {
                assert_eq!(job.job(&key).unwrap().state, RenderJobState::Published);
            }
            drop(job);
            assert_eq!(executor.runs, 1);
            let entries = artifacts
                .external_manifests(head, &snapshot.identity.digest)
                .unwrap();
            if fail {
                assert_eq!(entries.len(), 0);
            } else {
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].locator, head);
                assert!(
                    artifacts
                        .read_manifest(&entries[0].artifact)
                        .unwrap()
                        .is_some()
                );
            }
        }
    }
}
