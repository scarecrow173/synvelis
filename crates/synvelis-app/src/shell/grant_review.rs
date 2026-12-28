//! Local-only Grant Review. Ordinary commands can open the window. Only the
//! GPUI driver can deliver an action or complete its pinned confirmation.
mod card;

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use ruviform_ui::behavior::CommandIntent;
use ruviform_ui::dialog::{ConfirmationDialogAnswer, ConfirmationDialogRequest};
use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::ipc::Event;
use ruviform_ui::{LogicalSize, UiError, WindowDriver, WindowId, WindowSpec};
use ruviform_ui_gpui::{GpuiDriver, MountedAction, ViewMount, ViewMountPin};
use serde_json::json;
use synvelis_gateway::{CommitReceipt, GatewayError, OperationId};
use synvelis_project::{ProjectRevision, controller::ProjectBaselineIdentity};
use synvelis_workspace::gateway_ui::GatewayNoteReview;
use synvelis_workspace::{GatewayUi, GatewayUiError, ProjectSession, ViewType};

use super::{AppService, NativeShell, ViewCommand};
use crate::SynvelisApp;
use crate::screens::mount_screen_view;

pub(super) const TARGET: &str = "synvelis.gateway.review";
const TITLE: &str = "Grant Review";

pub(super) struct Host {
    service: Weak<RefCell<AppService>>,
    driver: Option<GpuiDriver>,
    pending: Option<GatewayNoteReview>,
    view: Option<(ProjectBaselineIdentity, ViewInstanceId)>,
    mount: Option<Rc<RefCell<Mount>>>,
}

struct Mount {
    service: Weak<RefCell<AppService>>,
    driver: GpuiDriver,
    pin: ViewMountPin,
    owner: ProjectBaselineIdentity,
    attached: Option<u32>,
    generation: u64,
    review: Option<GatewayNoteReview>,
    phase: Phase,
    published: Option<(ProjectRevision, Option<ProjectRevision>)>,
}

enum Phase {
    Waiting,
    Confirming,
    Approved,
    Accepted(OperationId),
    Committed(Box<CommitReceipt>),
    Undone,
    Redone,
    Rejected(String),
    Indeterminate(String),
    Unavailable(String),
}

impl Phase {
    fn button(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Waiting => Some(("approve", "Approve")),
            Self::Approved => Some(("apply", "Apply")),
            Self::Committed(_) => Some(("undo", "Undo")),
            Self::Undone => Some(("redo", "Redo")),
            _ => None,
        }
    }

    fn failure(error: GatewayUiError) -> Self {
        match error {
            GatewayUiError::Gateway(e) if matches!(e.code, GatewayError::Indeterminate { .. }) => {
                Self::Indeterminate(e.message)
            }
            GatewayUiError::Gateway(e) => Self::Rejected(e.message),
            _ => Self::Rejected(error.to_string()),
        }
    }
}

impl Host {
    pub(super) fn new(service: Weak<RefCell<AppService>>) -> Self {
        Self {
            service,
            driver: None,
            pending: None,
            view: None,
            mount: None,
        }
    }

    fn mount_for(&self, window: WindowId) -> Option<Rc<RefCell<Mount>>> {
        self.mount
            .as_ref()
            .filter(|m| m.borrow().pin.window == window)
            .cloned()
    }

    pub(super) fn retire(&mut self, window: WindowId) {
        if self.mount_for(window).is_some() {
            self.mount = None;
        }
    }

    pub(super) fn refresh(&self, tick: bool) {
        let (Some(mount), Some(service)) = (&self.mount, self.service.upgrade()) else {
            return;
        };
        let mut mount = mount.borrow_mut();
        if mount.attached.is_none() || mount.review.is_none() {
            return;
        }
        let service = service.borrow();
        let app = service.app();
        let session = app.workspace().session();
        let changed = mount.published != Some(revisions(session));
        if !mount.current(app) {
            mount.invalidate("Project or view attachment changed");
        } else if (tick || changed)
            && matches!(
                mount.phase,
                Phase::Waiting | Phase::Confirming | Phase::Approved
            )
            && let Some(review) = &mut mount.review
            && let Err(error) = review.check(session)
        {
            mount.phase = Phase::failure(error);
        } else if !changed {
            return;
        }
        mount.publish(session);
    }
}

impl NativeShell {
    /// Install the native dialog and mounted-action backend used by the other product windows.
    pub fn install_gateway_review_host(&mut self, driver: GpuiDriver) {
        self.grant_review.driver = Some(driver);
    }

    /// Supply or withdraw the host's one explicit proposal. A pending answer
    /// for the previous card can no longer authorize any decision.
    pub fn set_gateway_review(&mut self, review: Option<GatewayNoteReview>) -> Option<GatewayUi> {
        let host = &mut self.grant_review;
        let Some(mount) = &host.mount else {
            return std::mem::replace(&mut host.pending, review).map(GatewayNoteReview::into_ui);
        };
        let mut mount = mount.borrow_mut();
        let old = std::mem::replace(&mut mount.review, review);
        if mount.attached.is_none() {
            return old.map(GatewayNoteReview::into_ui);
        }
        if let Some(service) = host.service.upgrade() {
            let service = service.borrow();
            let app = service.app();
            if let Some(next) = mount
                .generation
                .checked_add(1)
                .filter(|_| mount.current(app))
            {
                mount.generation = next;
                mount.prepare(app.workspace().session());
            } else {
                host.pending = mount.review.take();
                mount.invalidate("Reopen Grant Review for the current session");
            }
            mount.publish(app.workspace().session());
        }
        old.map(GatewayNoteReview::into_ui)
    }

    /// Observe the actual runtime owner without exposing a mutable test port.
    #[cfg(any(feature = "gpui-test", feature = "real-os-scenario"))]
    pub fn inspect_workspace<R>(
        &self,
        read: impl FnOnce(&synvelis_workspace::WorkspaceManager<crate::ShellWindowHost>) -> R,
    ) -> Option<R> {
        let service = self.grant_review.service.upgrade()?;
        Some(read(service.borrow().app().workspace()))
    }

    /// The product window to inspect independently through the real OS driver.
    #[cfg(feature = "real-os-scenario")]
    #[must_use]
    pub fn gateway_review_pin(&self) -> Option<ViewMountPin> {
        self.grant_review
            .mount
            .as_ref()
            .map(|mount| mount.borrow().pin)
    }

    pub(super) fn dispatch_grant_review(
        &mut self,
        driver: &mut dyn WindowDriver,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        target: &str,
    ) {
        if target == TARGET
            || view != crate::screens::main_view_id()
            || !self.view_generation.contains_key(view)
            || !self.is_ready(window)
            || cmd.action_params.is_some()
        {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Grant Review actions require their native mount.".into(),
            );
            return;
        }
        match self.open_gateway_review() {
            Ok(opened) => driver.post_event(
                window,
                &Event::result_ok(&cmd.command_id, json!({"window_id":opened.to_string()})),
            ),
            Err(error) => {
                Self::reject_view_command(
                    driver,
                    window,
                    cmd.command_id.clone(),
                    error.to_string(),
                );
            }
        }
    }

    fn open_gateway_review(&mut self) -> Result<WindowId, UiError> {
        let host = &mut self.grant_review;
        if let Some(mount) = &host.mount {
            return Ok(mount.borrow().pin.window);
        }
        let mut driver = host
            .driver
            .clone()
            .ok_or_else(|| UiError::host("Grant Review unavailable without native delivery"))?;
        let service = host
            .service
            .upgrade()
            .ok_or_else(|| UiError::host("Project owner unavailable"))?;
        let mut service = service.borrow_mut();
        let workspace = service.app_mut().workspace_mut();
        let view = if let Some((owner, view)) = &host.view
            && owner.matches(workspace.session().controller())
            && workspace.registry().descriptor(*view).is_some()
        {
            if workspace.dock().owner_of(*view).is_some() {
                return Err(UiError::host("Grant Review is attached elsewhere"));
            }
            *view
        } else {
            let view = workspace
                .view_id_watermark()
                .max(2)
                .checked_add(1)
                .and_then(ViewInstanceId::new)
                .ok_or_else(|| UiError::host("No Grant Review view id available"))?;
            workspace
                .adopt_view(view, ViewType::Inspector, TITLE, None)
                .map_err(|e| UiError::host(e.to_string()))?;
            host.view = Some((workspace.session().controller().baseline_identity(), view));
            view
        };
        let screen = mount_screen_view(&self.attach_epochs, view, card::opening(), TITLE)?;
        let epoch = screen.attach_epoch();
        let generation = screen.generation();
        let window_spec = WindowSpec {
            title: "Synvelis — Grant Review".into(),
            logical_size: LogicalSize::new(1000, 710),
            ..WindowSpec::default()
        };
        let window = driver.create_view_window(
            &window_spec,
            ViewMount {
                host: screen,
                theme: None,
            },
        )?;
        let pin = ViewMountPin::new(window, view, epoch, generation);
        let mount = Rc::new(RefCell::new(Mount {
            service: host.service.clone(),
            driver: driver.clone(),
            pin,
            owner: workspace.session().controller().baseline_identity(),
            attached: None,
            generation: 1,
            review: host.pending.take(),
            phase: Phase::Waiting,
            published: None,
        }));
        let weak = Rc::downgrade(&mount);
        if let Err(e) = driver.bind_mounted_action_target(window, TARGET.into(), move |action| {
            if let Some(mount) = weak.upgrade() {
                Mount::deliver(&mount, action);
            }
        }) {
            mount
                .borrow_mut()
                .invalidate(&format!("Native action delivery unavailable: {e}"));
        }
        self.window_titles.insert(window, window_spec.title);
        host.mount = Some(mount);
        Ok(window)
    }

    pub(super) fn attach_grant_review(&mut self, window: WindowId, driver: &mut dyn WindowDriver) {
        let Some(mount) = self.grant_review.mount_for(window) else {
            return;
        };
        let mut mount = mount.borrow_mut();
        let view = format!("view-{}", mount.pin.view.get());
        mount.attached = self
            .attach_view(driver, window, &view, &[])
            .ok()
            .and_then(|data| data["generation"].as_u64()?.try_into().ok());
        if let Some(service) = mount.service.upgrade() {
            let service = service.borrow();
            let app = service.app();
            if !mount.current(app) {
                mount.invalidate("Project or view unavailable");
            } else if !matches!(mount.phase, Phase::Unavailable(_)) {
                mount.prepare(app.workspace().session());
            }
            mount.publish(app.workspace().session());
        }
    }
}

impl Mount {
    fn current(&self, app: &SynvelisApp) -> bool {
        let view = format!("view-{}", self.pin.view.get());
        let window = self.pin.window.to_string();
        self.owner.matches(app.workspace().session().controller())
            && app.workspace().dock().owner_of(self.pin.view) == Some(self.pin.window)
            && self.attached.is_some_and(|generation| {
                app.ui.controls.view_state(&view) == Some((Some(window.as_str()), generation, true))
            })
    }

    fn prepare(&mut self, session: &ProjectSession) {
        let Some(review) = &mut self.review else {
            self.invalidate("No local MIDI proposal and reviewer are configured");
            return;
        };
        if !matches!(
            review.surface().decision(),
            synvelis_workspace::SurfaceDecision::Pending
        ) {
            self.invalidate("This review was already decided");
            return;
        }
        match review.check(session) {
            Ok(()) => self.phase = Phase::Waiting,
            Err(error) => {
                self.review = None;
                self.phase = Phase::failure(error);
            }
        }
    }

    fn invalidate(&mut self, reason: &str) {
        self.review = None;
        self.phase = Phase::Unavailable(reason.into());
    }

    fn publish(&mut self, session: &ProjectSession) {
        self.published = Some(revisions(session));
        let spec = card::spec(self.review.as_ref(), &self.phase, self.generation, session);
        let mut driver = self.driver.clone();
        let window = self.pin.window;
        self.driver
            .queue_view_update(self.pin, spec, move |result| {
                if let Err(error) = result {
                    tracing::warn!(?error, %window, "could not publish Grant Review");
                    if matches!(error, ruviform_ui_gpui::ViewUpdateError::Rejected(_)) {
                        driver.request_close(window);
                    }
                }
            });
    }

    fn deliver(mount: &Rc<RefCell<Self>>, delivery: MountedAction) {
        let mut state = mount.borrow_mut();
        if delivery.pin() != state.pin {
            return;
        }
        let CommandIntent::Action { target, action, .. } = delivery.into_intent() else {
            return;
        };
        let Some((generation, action)) = action.split_once('.') else {
            return;
        };
        if target != TARGET || generation.parse::<u64>() != Ok(state.generation) {
            return;
        }
        if state
            .phase
            .button()
            .is_none_or(|(allowed, _)| allowed != action)
        {
            return;
        }
        let Some(service) = state.service.upgrade() else {
            return;
        };
        let mut service = service.borrow_mut();
        let app = service.app_mut();
        if !state.current(app) {
            state.invalidate("Project or view attachment changed");
        } else if app.recorder.active() {
            state.invalidate("Recording is active");
        } else if matches!(state.phase, Phase::Waiting) {
            state.confirm(Rc::downgrade(mount), app.workspace().session());
        } else if let Err(error) =
            crate::app::project_mutation_gate(app.workspace().session(), "editing a reviewed note")
        {
            state.phase = Phase::Rejected(error.message);
        } else {
            let before = app.workspace().session().revision();
            state.edit(app.workspace_mut().session_mut());
            if before != app.workspace().session().revision() {
                app.publish_project_length();
                app.ui_pump();
            }
        }
        state.publish(app.workspace().session());
    }

    fn confirm(&mut self, mount: Weak<RefCell<Self>>, session: &ProjectSession) {
        let Some(review) = &mut self.review else {
            return;
        };
        if let Err(error) = review.check(session) {
            self.phase = Phase::failure(error);
            return;
        }
        let generation = self.generation;
        let request = ConfirmationDialogRequest::new(
            "Approve this MIDI note?".into(),
            card::confirmation(review.surface()),
            "Confirm".into(),
            "Cancel".into(),
        );
        self.phase = Phase::Confirming;
        let queued = request.and_then(|request| {
            self.driver
                .queue_confirmation(self.pin, request, move |answer| {
                    let Some(mount) = mount.upgrade() else { return };
                    let mut state = mount.borrow_mut();
                    if state.generation != generation || !matches!(state.phase, Phase::Confirming) {
                        return;
                    }
                    let Some(service) = state.service.upgrade() else {
                        return;
                    };
                    let service = service.borrow();
                    let app = service.app();
                    let session = app.workspace().session();
                    if !state.current(app) || app.recorder.active() {
                        state.invalidate("Project or view attachment changed");
                    } else {
                        match answer {
                            Ok(ConfirmationDialogAnswer::Confirmed) => {
                                if let Some(review) = &mut state.review {
                                    state.phase = review
                                        .approve(session)
                                        .map_or_else(Phase::failure, |()| Phase::Approved);
                                }
                            }
                            Ok(ConfirmationDialogAnswer::Cancelled) => state.phase = Phase::Waiting,
                            Ok(_) => state.invalidate("Unsupported local confirmation response"),
                            Err(error) => state
                                .invalidate(&format!("Local confirmation unavailable: {error}")),
                        }
                    }
                    state.publish(session);
                })
        });
        if let Err(error) = queued {
            self.invalidate(&format!("Local confirmation unavailable: {error}"));
        }
    }

    fn edit(&mut self, session: &mut ProjectSession) {
        let Some(review) = &mut self.review else {
            return;
        };
        self.phase = match &self.phase {
            Phase::Approved => match review.accept(session) {
                Ok(operation) => {
                    self.phase = Phase::Accepted(operation);
                    self.publish(session);
                    let Some(review) = &mut self.review else {
                        return;
                    };
                    review
                        .commit(session, operation)
                        .map_or_else(Phase::failure, |receipt| {
                            Phase::Committed(Box::new(receipt))
                        })
                }
                Err(error) => Phase::failure(error),
            },
            Phase::Committed(receipt) => {
                let Some(operation) = receipt.operation else {
                    return;
                };
                history(review.undo(session, operation), Phase::Undone)
            }
            Phase::Undone => history(review.redo(session), Phase::Redone),
            _ => return,
        }
    }
}

fn revisions(session: &ProjectSession) -> (ProjectRevision, Option<ProjectRevision>) {
    (
        session.revision(),
        session.controller().saved().map(|saved| saved.revision),
    )
}

fn history(result: Result<bool, GatewayUiError>, success: Phase) -> Phase {
    match result {
        Ok(true) => success,
        Ok(false) => Phase::Rejected("History tip moved".into()),
        Err(error) => Phase::failure(error),
    }
}
