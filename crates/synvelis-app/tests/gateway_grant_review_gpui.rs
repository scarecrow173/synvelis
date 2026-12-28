//! GPUI `TestAppContext` input, real Gateway and product owner. The test
//! platform answers prompts; no physical-input or OS-window claim.
#![cfg(feature = "gpui-test")]

#[path = "common/gateway_review.rs"]
mod fixture;
#[path = "common/local_note.rs"]
mod local_note;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use fixture::{GRANT, Observed, expected_project, observe};
use local_note::{Evidence, provision};
use ruviform_ui::ipc::Intent;
use ruviform_ui::view::ComponentKey;
use ruviform_ui::{DriverEvent, LogicalSize, WindowDriver, WindowId, WindowLifecycle, WindowSpec};
use ruviform_ui_gpui::{DrawnPlan, GpuiObserver, SimulatedInput, ViewMount, ViewMountPin};
use ruviform_ui_test::ScenarioTarget;
use serde_json::{Value, json};
use synvelis_app::{
    NativeShell, main_view_id, main_view_instance, main_view_targets, mount_main_view,
};
use synvelis_gateway::*;
use synvelis_project::{NoteId, SnapshotEnvelope};

struct Mounted {
    ui: GpuiObserver,
    shell: Rc<RefCell<NativeShell>>,
    main: WindowId,
    card: WindowId,
    evidence: Evidence,
}

impl Mounted {
    fn new() -> Self {
        Self::mount(provision())
    }

    fn mount(
        (app, review, evidence): (
            synvelis_app::SynvelisApp,
            synvelis_workspace::gateway_ui::GatewayNoteReview,
            Evidence,
        ),
    ) -> Self {
        let mut ui = GpuiObserver::new();
        let host = mount_main_view(
            &app.attach_epoch_allocator(),
            &app.main_screen_cell().borrow(),
        )
        .unwrap();
        let identity = (host.view_id(), host.attach_epoch(), host.generation());
        let main = ui
            .driver_mut()
            .create_view_window(
                &WindowSpec {
                    logical_size: LogicalSize::new(1440, 960),
                    ..WindowSpec::default()
                },
                ViewMount { host, theme: None },
            )
            .unwrap();
        let picture = app.picture_output();
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        shell.install_picture_mount(
            ui.driver().clone(),
            ViewMountPin::new(main, identity.0, identity.1, identity.2),
            picture,
        );
        shell.install_gateway_review_host(ui.driver().clone());
        assert!(shell.set_gateway_review(Some(review)).is_none());
        let mut mounted = Self {
            ui,
            shell: Rc::new(RefCell::new(shell)),
            main,
            card: main,
            evidence,
        };
        mounted.settle();
        mounted.open();
        mounted
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            let shell = self.shell.clone();
            let main = self.main;
            self.ui.settle(move |event, driver| {
                let ready = matches!(&event, DriverEvent::Windowed { window, event: WindowLifecycle::Ready } if *window == main);
                let mut shell = shell.borrow_mut();
                shell.handle(event, driver);
                if ready {
                    shell.attach_view(driver, main, &main_view_id(), &main_view_targets()).unwrap();
                }
            });
        }
    }

    fn open(&mut self) {
        self.click(self.main, "project.grant-review");
        self.card = self
            .ui
            .driver()
            .windows()
            .into_iter()
            .find(|&w| w != self.main)
            .expect("Grant Review product window");
    }

    fn pin(&self, window: WindowId) -> ScenarioTarget {
        let view = self.ui.observe(window).unwrap();
        ScenarioTarget {
            window,
            view: view.view,
            attach_epoch: view.attach_epoch,
            generation: view.generation,
            component: None,
        }
    }

    fn click(&mut self, window: WindowId, key: &str) {
        let frame = self.ui.inspect_frame(&self.pin(window)).unwrap();
        let target = ComponentKey::from(key);
        assert!(
            frame.clipped.contains_key(&target),
            "not in viewport: {key}, drawn {:?}",
            self.ui.drawn(window)
        );
        self.ui
            .simulate(&frame, SimulatedInput::Click(target))
            .unwrap();
        self.settle();
    }

    fn label(&self, key: &str) -> String {
        let drawn = self.ui.drawn(self.card).unwrap();
        drawn
            .components
            .iter()
            .find_map(|component| match &component.plan {
                DrawnPlan::Label { text } if component.key.0 == key => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {key} on {drawn:?}"))
    }

    fn has(&self, key: &str) -> bool {
        self.ui
            .drawn(self.card)
            .unwrap()
            .components
            .iter()
            .any(|c| c.key.0 == key)
    }

    fn status(&self, state: &str) {
        let actual = self.label("review.state");
        assert!(actual.starts_with(state), "expected {state}, saw {actual}");
    }

    fn observed(&self) -> Observed {
        self.shell
            .borrow()
            .inspect_workspace(|workspace| observe(workspace.session(), self.evidence.root.path()))
            .unwrap()
    }

    fn proposal(&self) -> ProposalView {
        self.evidence
            .proposals
            .view(&self.evidence.proposal)
            .unwrap()
    }

    fn prompt(&mut self) {
        self.status("Pending local approval");
        self.click(self.card, "review.approve");
        self.status("Waiting for local confirmation");
        assert!(self.proposal().approval.is_none());
        assert!(!self.has("review.apply"));
    }

    fn answer(&mut self, caption: &str) {
        assert!(self.ui.simulate_local_confirmation_button(caption).unwrap());
        self.settle();
    }

    fn approve(&mut self) {
        self.prompt();
        self.answer("Confirm");
        self.status("Approved");
        assert_eq!(
            self.proposal().approval.unwrap().status,
            ApprovalStatus::Granted
        );
    }

    fn ipc(&mut self, window: WindowId, op: &str, params: Value) {
        self.shell.borrow_mut().handle(
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Action(Intent::new("test-request", op, params)),
            },
            self.ui.driver_mut(),
        );
        self.settle();
    }

    fn raw(&mut self, window: WindowId, action: &str) {
        let origin = format!("view-{}", self.pin(self.card).view.get());
        let mut params = json!({
            "command_id":"forged", "expect_receipt":false,
            "intent":{"kind":"action","target":"synvelis.gateway.review",
                "control_id":format!("review.{action}"), "action":format!("1.{action}"),
                "sequence":1, "origin_view":origin}
        });
        synvelis_app::binding::decode_view_command(&params).unwrap();
        self.ipc(
            window,
            synvelis_app::binding::COMMAND_INTENT_OP,
            params.clone(),
        );
        params["intent"]["params"] = json!({"confirmed":true});
        assert!(synvelis_app::binding::decode_view_command(&params).is_err());
        self.ipc(window, synvelis_app::binding::COMMAND_INTENT_OP, params);
    }

    fn click_lookalike_in_another_window(&mut self) {
        use ruviform_ui::view::{
            A11ySpec, ButtonSpec, ComponentSpec, ComponentVisualState, ViewHost, ViewSpec,
        };
        let epoch = self
            .shell
            .borrow()
            .attach_epoch_allocator()
            .borrow_mut()
            .mint();
        let mut host = ViewHost::new(synvelis_app::secondary_view_instance(), epoch);
        host.mount(ViewSpec {
            root: ComponentSpec::Button(ButtonSpec {
                key: ComponentKey::from("review.approve"),
                label: "Approve".into(),
                target: "synvelis.gateway.review".into(),
                action: "1.approve".into(),
                params: None,
                visual: ComponentVisualState::default(),
                a11y: A11ySpec::default(),
            }),
        })
        .unwrap();
        let other = self
            .ui
            .driver_mut()
            .create_view_window(&WindowSpec::default(), ViewMount { host, theme: None })
            .unwrap();
        self.settle();
        self.shell
            .borrow_mut()
            .attach_view(
                self.ui.driver_mut(),
                other,
                &synvelis_app::secondary_view_id(),
                &[],
            )
            .unwrap();
        self.settle();
        self.click(other, "review.approve");
        self.ui.driver_mut().request_close(other);
        self.settle();
    }

    fn edit_base(&mut self) {
        let before = self.observed();
        let old = before.project.ppqn.0;
        self.ipc(self.main, "syn.project.set_ppqn",
            json!({"old_ppqn":old,"new_ppqn":old*2,"policy":"exact","expected_revision":before.revision.0}));
        assert_eq!(self.observed().revision.0, before.revision.0 + 1);
    }

    #[track_caller]
    fn assert_unapproved(&self, before: &Observed) {
        assert!(self.proposal().approval.is_none());
        assert!(self.proposal().apply.is_none());
        assert_eq!(&self.observed(), before);
    }
}

fn assert_card_and_change_selection(m: &mut Mounted, before: &Observed, digest: &ContentDigest) {
    let proposal = &m.evidence.proposal;
    assert!(
        m.label("review.project")
            .contains(&before.project.project_id.to_tagged())
    );
    assert!(m.label("review.proposal").contains(proposal.as_str()));
    assert!(m.label("review.digest").contains(digest.as_str()));
    let change = m.label("review.change");
    let target = m.label("review.target");
    assert!(target.contains(&m.evidence.source.to_tagged()));
    assert!(target.contains(&NoteId::new(before.project.id_watermark).to_tagged()));
    assert!(change.contains("Add key 67 at tick 720 for 240 ticks, velocity 90"));
    for clip in before.project.clips.values() {
        assert_eq!(
            m.label("review.linked").contains(&clip.id.to_tagged()),
            clip.source_id == m.evidence.source
        );
    }
    assert!(m.label("review.task").contains(fixture::TASK));
    assert!(m.label("review.grant").contains("approve-to-apply"));
    assert!(m.label("review.grant").contains("expires at 2000 ms"));
    assert!(m.label("review.grant").contains("unlimited applies"));
    assert!(
        m.label("review.scope.note.1")
            .contains("shared-source write")
    );
    assert!(
        m.label("review.scope")
            .contains(&m.evidence.source.to_tagged())
    );
    m.ipc(
        m.main,
        "syn.view.select",
        json!({"view_id":main_view_id(),"row":2}),
    );
    let other = before
        .project
        .clips
        .values()
        .find(|c| c.source_id != m.evidence.source)
        .unwrap();
    assert_eq!(
        m.shell.borrow().inspect_workspace(|w| w
            .state(main_view_instance())
            .unwrap()
            .inspection_focus
            .target),
        Some(Some(synvelis_workspace::SemanticTarget::Clip(other.id)))
    );
    assert_eq!(m.label("review.change"), change);
    assert_eq!(m.label("review.target"), target);
}

fn assert_committed(
    m: &Mounted,
    before: &Observed,
    after: &Observed,
    approval: &ApprovalRef,
    digest: &ContentDigest,
) {
    assert_eq!(
        after.project,
        expected_project(&before.project, m.evidence.source)
    );
    assert_eq!(
        after.history.as_slice(),
        std::slice::from_ref(&before.project)
    );
    assert_eq!(after.revision.0, before.revision.0 + 1);
    assert_eq!(after.saved, before.saved);
    assert_eq!(after.head, before.head);
    assert_eq!(after.builds, before.builds + 1);
    assert_eq!(after.commits.len(), 1);
    let (seq, record) = &after.commits[0];
    let operation = record.operation.unwrap();
    let RetryOutcome::Settled(CommitOutcome::Committed(actual)) =
        m.evidence.gate.reconcile(operation)
    else {
        panic!("missing actual gate receipt")
    };
    assert_eq!(actual.proposal.as_ref(), Some(&m.evidence.proposal));
    assert_eq!(actual.operation, Some(operation));
    assert_eq!(actual.journal_seq, *seq);
    assert_eq!(actual.commit.raw(), u128::from(*seq));
    assert_eq!(actual.base_revision, before.revision);
    assert_eq!(actual.revision, after.revision);
    assert_eq!(record.approval.as_ref(), Some(approval));
    assert_eq!(record.digest.as_deref(), Some(digest.as_str()));
    assert_eq!(
        serde_json::from_slice::<SnapshotEnvelope>(&record.state)
            .unwrap()
            .project,
        after.project
    );
    assert_eq!(
        m.label("review.operation"),
        format!(
            "Operation {}  ·  Commit {}",
            operation.to_tagged(),
            actual.commit.to_tagged()
        )
    );
    assert_eq!(
        m.label("review.state"),
        format!(
            "Committed · Revision {} → {}  ·  Journal sequence {}",
            before.revision.0, after.revision.0, seq
        )
    );
    assert_eq!(
        m.label("review.publication"),
        format!(
            "Live revision {}  ·  Engine pending  ·  Saved revision {}",
            after.revision.0, before.saved.revision.0
        )
    );
}

#[derive(Clone, Copy, Debug)]
enum Stale {
    Revoke,
    RevokeTask,
    Expire,
    Base,
    Reopen,
    Detach,
    HostDetach,
    Close,
}

impl Mounted {
    fn invalidate(&mut self, case: Stale) -> Observed {
        let mut expected = self.observed();
        let pin = self.pin(self.card);
        match case {
            Stale::Revoke => {
                self.evidence
                    .gate
                    .revoke_grant(&GrantRef::new(GRANT).unwrap())
                    .unwrap();
            }
            Stale::Expire => self.evidence.clock.set(PolicyInstant::new(2_001)),
            Stale::Base => {
                self.edit_base();
                expected = self.observed();
            }
            Stale::Reopen => {
                let owner = self
                    .shell
                    .borrow()
                    .inspect_workspace(|w| w.session().controller().baseline_identity())
                    .unwrap();
                self.ipc(self.main, "syn.project.reload", json!({}));
                assert_eq!(
                    self.shell
                        .borrow()
                        .inspect_workspace(|w| owner.matches(w.session().controller())),
                    Some(false)
                );
                assert_eq!(self.observed().project, expected.project);
                assert_eq!(self.observed().revision, expected.revision);
                expected = self.observed();
            }
            Stale::Detach => {
                let view = format!("view-{}", pin.view.get());
                self.ipc(
                    self.card,
                    "syn.view.detach",
                    json!({"view_id":view,"reason":"unmount"}),
                );
                self.ipc(
                    self.card,
                    "syn.view.attach",
                    json!({"view_id":view,"window_id":self.card.to_string()}),
                );
                self.status("Unavailable");
            }
            Stale::HostDetach => {
                assert_ne!(
                    self.ui.detach_view(self.card, "unmount").unwrap(),
                    pin.generation
                );
            }
            Stale::Close => {
                self.ui.driver_mut().request_close(self.card);
                self.settle();
                assert!(!self.ui.driver().windows().contains(&self.card));
                self.open();
                self.status("Unavailable");
                assert!(!self.has("review.approve"));
                let new = self.pin(self.card);
                assert_eq!(new.view, pin.view);
                assert_ne!(new.attach_epoch, pin.attach_epoch);
                assert_ne!(new.window, pin.window);
            }
            Stale::RevokeTask => self
                .evidence
                .gate
                .revoke_task(&TaskRef::new(fixture::TASK).unwrap())
                .unwrap(),
        }
        expected
    }
}

#[test]
fn mounted_gateway_grant_review_approves_then_applies_the_displayed_proposal() {
    let mut m = Mounted::new();
    let before = m.observed();
    let pin = m.pin(m.card);
    let changeset = m.proposal().changeset;
    assert_card_and_change_selection(&mut m, &before, &changeset.digest);
    // The authority defines the expiry instant itself as still live.
    m.evidence.clock.set(PolicyInstant::new(2_000));
    m.prompt();
    m.assert_unapproved(&before);
    m.answer("Confirm");
    m.status("Approved");
    let approved = m.proposal().approval.unwrap();
    let receipt = approved.receipt.unwrap();
    assert_eq!(approved.status, ApprovalStatus::Granted);
    assert_eq!(receipt.approved_by.kind(), PrincipalKind::Human);
    assert_eq!(receipt.approved_by.id(), "reviewer");
    assert_eq!(receipt.proposal, m.evidence.proposal);
    assert_eq!(receipt.digest, changeset.digest);
    assert_eq!(receipt.expected_revision, before.revision);
    assert!(
        m.label("review.approval")
            .contains(approved.approval.as_str())
    );
    assert!(m.proposal().apply.is_none());
    assert_eq!(m.observed(), before);
    assert!(!m.has("review.approve"));

    m.click(m.card, "review.apply");
    m.status("Committed");
    let after = m.observed();
    assert_committed(&m, &before, &after, &approved.approval, &changeset.digest);
    assert_eq!(m.pin(m.card), pin);
    assert!(!m.has("review.apply"));
    m.raw(m.card, "apply");
    assert_eq!(m.observed(), after);

    m.click(m.card, "review.undo");
    m.status("Undone");
    let undone = m.observed();
    assert_eq!(undone.project, before.project);
    assert_eq!(undone.saved, before.saved);
    assert_eq!(undone.head, before.head);
    assert_eq!(undone.commits.len(), 2);
    assert_eq!(undone.commits[1].1.principal, receipt.approved_by);
    assert_eq!(
        undone.history.as_slice(),
        std::slice::from_ref(&after.project)
    );
    assert_eq!(
        m.shell.borrow().inspect_workspace(|workspace| workspace
            .session()
            .controller()
            .undo_candidate()
            .is_none()
            && workspace.session().controller().redo_candidate() == Some(&after.project)),
        Some(true)
    );
    assert!(!m.has("review.operation"));
    assert!(!m.has("review.undo"));
    m.click(m.card, "review.redo");
    m.status("Redone");
    let redone = m.observed();
    assert_eq!(redone.project, after.project);
    assert_eq!(redone.history, after.history);
    assert_eq!(redone.saved, before.saved);
    assert_eq!(redone.head, before.head);
    assert_eq!(redone.commits.len(), 3);
    assert!(!m.has("review.redo"));
}

#[test]
fn mounted_gateway_grant_review_refuses_stale_and_nonlocal_actions() {
    let mut m = Mounted::new();
    let before = m.observed();
    m.click_lookalike_in_another_window();
    m.raw(m.card, "approve");
    m.raw(m.main, "approve");
    m.ipc(
        m.card,
        "syn.gateway.approve",
        json!({"confirmed":true,"caller":"reviewer","decision":"approve"}),
    );
    assert!(!m.ui.simulate_local_confirmation_button("Confirm").unwrap());
    m.assert_unapproved(&before);
    m.prompt();
    m.answer("Cancel");
    m.assert_unapproved(&before);
    m.prompt();
    let ui = m.shell.borrow_mut().set_gateway_review(None).unwrap();
    let other = ui
        .bind_note_review(
            m.evidence.gate.clone(),
            m.evidence.other,
            AdapterId::new(8),
            &m.evidence.credential,
        )
        .unwrap();
    let second = other.surface().proposal().clone();
    let digest = other.surface().digest().clone();
    assert_ne!(digest, m.proposal().changeset.digest);
    m.shell.borrow_mut().set_gateway_review(Some(other));
    m.settle();
    m.answer("Confirm");
    m.assert_unapproved(&before);
    assert!(
        m.evidence
            .proposals
            .view(&second)
            .unwrap()
            .approval
            .is_none()
    );
    assert!(m.label("review.digest").contains(digest.as_str()));
    assert!(m.label("review.change").contains("Add key 71"));
    m.status("Pending local approval");

    let changes = [
        Stale::Revoke,
        Stale::RevokeTask,
        Stale::Expire,
        Stale::Base,
        Stale::Reopen,
    ];
    for case in changes
        .into_iter()
        .chain([Stale::Detach, Stale::HostDetach, Stale::Close])
    {
        let mut m = Mounted::new();
        m.prompt();
        let expected = m.invalidate(case);
        m.answer("Confirm");
        m.assert_unapproved(&expected);
        assert!(!m.has("review.apply"), "{case:?}");
        assert!(!m.has("review.operation"), "{case:?}");
    }
    for case in changes {
        let mut m = Mounted::new();
        m.approve();
        let granted = m.observed();
        m.raw(m.card, "apply");
        assert!(m.proposal().apply.is_none());
        assert_eq!(m.observed(), granted);
        let expected = m.invalidate(case);
        assert_eq!(expected.commits, [] as [(u64, CommitRecord); 0]);
        if matches!(case, Stale::Revoke | Stale::RevokeTask | Stale::Expire) {
            m.click(m.card, "review.apply");
            m.status("Rejected");
        }
        assert!(m.proposal().apply.is_none(), "{case:?}");
        assert!(!m.has("review.operation"), "{case:?}");
        assert!(!m.has("review.apply"), "{case:?}");
        assert_eq!(m.observed(), expected, "{case:?}");
    }
}

#[test]
fn review_needs_the_original_project_owner_and_a_live_local_credential() {
    for different_gate in [true, false] {
        let (app, review, evidence) = provision();
        let (_other_app, _other_review, foreign) = provision();
        let before = observe(app.workspace().session(), evidence.root.path());
        let (gate, credential) = if different_gate {
            (foreign.gate.clone(), &evidence.credential)
        } else {
            (evidence.gate.clone(), &foreign.credential)
        };
        let ui = review.into_ui();
        let proposal = ui.surface(evidence.other).unwrap().proposal().clone();
        assert!(
            ui.bind_note_review(gate, evidence.other, AdapterId::new(8), credential)
                .is_err()
        );
        assert!(
            evidence
                .proposals
                .view(&proposal)
                .unwrap()
                .approval
                .is_none()
        );
        assert_eq!(
            observe(app.workspace().session(), evidence.root.path()),
            before
        );
    }

    let mut m = Mounted::new();
    let before = m.observed();
    let (_other_app, foreign, foreign_evidence) = provision();
    m.shell.borrow_mut().set_gateway_review(Some(foreign));
    m.settle();
    m.status("Rejected");
    assert!(!m.has("review.digest"));
    assert!(!m.has("review.approve"));
    assert!(
        foreign_evidence
            .proposals
            .view(&foreign_evidence.proposal)
            .unwrap()
            .approval
            .is_none()
    );
    m.assert_unapproved(&before);

    for confirmed in [false, true] {
        let mut m = Mounted::mount(local_note::provision_with_reviewer_ttl(Some(500)));
        let before = m.observed();
        m.prompt();
        if confirmed {
            m.answer("Confirm");
            m.status("Approved");
        }
        m.evidence.clock.set(PolicyInstant::new(1_501));
        if confirmed {
            m.click(m.card, "review.apply");
            assert!(m.proposal().apply.is_none());
        } else {
            m.answer("Confirm");
            m.assert_unapproved(&before);
        }
        m.status("Rejected");
        assert!(m.label("review.state").contains("local review authority"));
        assert!(!m.has("review.apply"));
        assert_eq!(m.observed(), before);
    }
}

#[test]
fn a_double_click_commits_once_and_a_later_save_updates_only_publication() {
    let mut m = Mounted::new();
    let before = m.observed();
    m.approve();
    let frame = m.ui.inspect_frame(&m.pin(m.card)).unwrap();
    m.ui.simulate(&frame, SimulatedInput::DoubleClick("review.apply".into()))
        .unwrap();
    m.settle();
    m.status("Committed");
    let operation = m.label("review.operation");
    let committed = m.observed();
    assert_eq!(
        committed.project,
        expected_project(&before.project, m.evidence.source)
    );
    assert_eq!(
        committed.history.as_slice(),
        std::slice::from_ref(&before.project)
    );
    assert_eq!(committed.commits.len(), 1);
    assert_eq!(committed.revision.0, before.revision.0 + 1);
    assert_eq!(committed.saved, before.saved);
    assert_eq!(committed.head, before.head);
    m.ipc(m.main, "syn.project.save", json!({}));
    let saved = m.observed();
    assert_ne!(saved.head, before.head);
    assert_eq!(saved.saved.revision, committed.revision);
    assert_eq!(saved.project, committed.project);
    assert_eq!(saved.history, committed.history);
    assert_eq!(saved.commits, committed.commits);
    assert_eq!(m.label("review.operation"), operation);
    assert_eq!(
        m.label("review.publication"),
        format!(
            "Live revision {}  ·  Engine pending  ·  Saved revision {}",
            committed.revision.0, committed.revision.0
        )
    );
}

#[test]
fn reviewed_history_cannot_cross_a_later_manual_edit() {
    for step in ["review.undo", "review.redo"] {
        let mut m = Mounted::new();
        m.approve();
        m.click(m.card, "review.apply");
        m.status("Committed");
        if step == "review.redo" {
            m.click(m.card, "review.undo");
            m.status("Undone");
        }
        m.edit_base();
        let edited = m.observed();
        m.click(m.card, step);
        m.status("Rejected");
        assert_eq!(m.observed(), edited);
        assert!(!m.has("review.operation"));
    }
}

#[test]
fn reopened_project_does_not_inherit_the_committed_receipt() {
    let mut m = Mounted::new();
    let before = m.observed();
    m.approve();
    m.click(m.card, "review.apply");
    assert!(m.has("review.operation"));
    let committed = m.observed();
    m.ipc(m.main, "syn.project.reload", json!({}));
    m.status("Unavailable");
    let reopened = m.observed();
    assert_eq!(reopened.project, before.project);
    assert_eq!(reopened.saved, before.saved);
    assert_eq!(reopened.head, before.head);
    assert_eq!(reopened.commits, committed.commits);
    assert!(!m.has("review.operation"));
    assert!(!m.has("review.undo"));
}
