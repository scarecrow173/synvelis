//! The product supports exactly one cross-window move. RF owns pointer
//! capture, placement, opaque permits and the atomic root exchange.
#[cfg(all(test, feature = "gpui-test"))]
mod tests;

use super::{DockBodies, MountedDock, Port, State};
use crate::{
    SynvelisApp,
    screens::{
        DeckAction, main_view_id, main_view_instance, secondary_view_id, secondary_view_instance,
    },
};
use ruviform_ui::{
    DockDestination, DockDrop, DockExternalAuthority, DockExternalDecision, DockExternalFailure,
    DockExternalMount, DockExternalRequest, DockExternalRollback, DockHostStamp, DockMountReceipt,
    DockRelocationError as Error, DockTarget, DropZone, LogicalSize, ValidatedDockDrop,
    WindowDriver, WindowId, WindowSpec, view::ViewHost,
};
use ruviform_ui_gpui::{DockPublishedPair, DockPublishedSource, GpuiDriver, ViewMountPin};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};

const DEADLINE: Duration = Duration::from_secs(5);

fn floating() -> WindowSpec {
    WindowSpec {
        title: "Synvelis — Detached Transport".into(),
        logical_size: LogicalSize::new(540, 400),
        ..WindowSpec::default()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DeckMove {
    pub main: WindowId,
    pub source: WindowId,
    pub main_generation: u32,
    pub deck_generation: u32,
}

impl DeckMove {
    fn destination(self, action: DeckAction) -> Result<DockDestination, Error> {
        match action {
            DeckAction::Detach if self.source == self.main => {
                Ok(DockDestination::Detach(floating()))
            }
            DeckAction::Redock if self.source != self.main => {
                Ok(DockDestination::Redock(DockTarget::Zone {
                    window: self.main,
                    anchor: main_view_instance(),
                    zone: DropZone::Tab,
                }))
            }
            _ => Err(Error::Unsupported),
        }
    }

    fn validate(self, app: &SynvelisApp) -> Result<(), Error> {
        let deck = secondary_view_instance();
        let ws = app.workspace();
        if ws.dock().owner_of(main_view_instance()) != Some(self.main)
            || ws.dock().owner_of(deck) != Some(self.source)
            || ws.active_view_in(self.source) != Some(deck)
            || (self.source != self.main
                && ws.active_view_in(self.main) != Some(main_view_instance()))
        {
            return Err(Error::LayoutChanged);
        }
        for (id, owner, generation) in [
            (main_view_id(), self.main, self.main_generation),
            (secondary_view_id(), self.source, self.deck_generation),
        ] {
            if app.ui.controls.view_state(&id) != Some((Some(&owner.to_string()), generation, true))
            {
                return Err(Error::LayoutChanged);
            }
        }
        Ok(())
    }
}

struct Waiting {
    mount: DockExternalMount,
    bodies: DockBodies,
    started: Instant,
    measured: bool,
}

enum Phase {
    Waiting(Box<Waiting>),
    Publishing,
    Completed(Result<DockPublishedPair, DockExternalFailure>),
}

pub(super) struct Transfer {
    deck: DeckMove,
    receipt: DockMountReceipt,
    command: Option<String>,
    phase: Phase,
}

/// Drained before the next product event. Completion is not a paint receipt.
pub(crate) struct Published {
    pub pair: DockPublishedPair,
    pub binding: Value,
    pub main: ViewMountPin,
    pub driver: GpuiDriver,
}

impl State {
    fn stamp(&self, app: &SynvelisApp, window: WindowId) -> Result<DockHostStamp, Error> {
        let mount = self.mounts.get(&window).ok_or(Error::InvalidHost)?;
        let current = mount.published.as_ref().ok_or(Error::NotReady)?;
        if mount.pending.is_some()
            || mount.rollback.is_some()
            || app.workspace.dock().tree(window) != Some(&current.layout)
            || self
                .controller
                .projection(window)
                .map(ruviform_ui::DockProjection::spec)
                != Some(current.spec())
        {
            return Err(Error::LayoutChanged);
        }
        Ok(DockHostStamp {
            epoch: mount.pin.attach_epoch,
            generation: mount.pin.generation,
        })
    }

    fn prepare(
        &mut self,
        app: &mut SynvelisApp,
        driver: &mut GpuiDriver,
        deck: DeckMove,
        destination: DockDestination,
        release: Option<ValidatedDockDrop>,
    ) -> Result<(DockExternalMount, DockBodies), DockExternalFailure> {
        deck.validate(app)?;
        for (name, view) in [
            (main_view_id(), main_view_instance()),
            (secondary_view_id(), secondary_view_instance()),
        ] {
            app.check_dock_view_free(&name, view)
                .map_err(|_| Error::Busy)?;
        }
        let source = self.stamp(app, deck.source)?;
        let (action, target_stamp) = match &destination {
            DockDestination::Detach(_) if deck.source == deck.main => (DeckAction::Redock, None),
            DockDestination::Redock(_)
                if destination == deck.destination(DeckAction::Redock)? =>
            {
                (DeckAction::Detach, Some(self.stamp(app, deck.main)?))
            }
            _ => return Err(Error::Unsupported.into()),
        };
        let main_tab = self.mounts[&deck.main].main_tab;
        let bodies = DockBodies::build(
            &app.workspace,
            &[main_view_instance(), secondary_view_instance()],
            &app.main_screen_cell().borrow(),
            self.revision().map_err(|_| Error::InvalidHost)?,
            main_tab,
            action,
        )
        .map_err(|_| Error::InvalidHost)?;
        let target = match destination {
            DockDestination::Detach(spec) => {
                let window = driver.create_window(&spec).map_err(Error::Driver)?;
                if let Err(error) = app.workspace.adopt_reserved_window(window, &spec) {
                    let mut failure =
                        DockExternalFailure::from(Error::Driver(ruviform_ui::UiError::Internal {
                            message: error.to_string(),
                        }));
                    failure.cleanup_error = driver.destroy_window(window).err();
                    return Err(failure);
                }
                DockTarget::Window(window)
            }
            DockDestination::Redock(target) => target,
            _ => return Err(Error::Unsupported.into()),
        };
        let provisional = target_stamp.is_none();
        let epochs = app.attach_epoch_allocator();
        let result = app
            .workspace
            .begin_transfer(secondary_view_instance(), target)
            .map_err(|_| DockExternalFailure::from(Error::LayoutChanged))
            .and_then(|token| {
                let request = DockExternalRequest {
                    token,
                    deadline: DEADLINE,
                    provisional,
                    endpoints: [Some(source), target_stamp],
                };
                let mut result = app.workspace.prepare_dock_relocation(
                    &mut self.controller,
                    request,
                    release,
                    |window| {
                        let view = if window == deck.main {
                            main_view_instance()
                        } else {
                            secondary_view_instance()
                        };
                        ViewHost::new(view, epochs.borrow_mut().mint())
                    },
                    |v| bodies.lookup(v),
                );
                if let Err(failure) = &mut result
                    && matches!(failure.rollback, DockExternalRollback::NotAttempted)
                {
                    failure.rollback = match app.workspace.abort_transfer(token) {
                        Ok(()) => DockExternalRollback::Aborted {
                            cleanup: provisional.then_some(target.window()),
                        },
                        Err(_) => DockExternalRollback::Failed(Box::new(Error::Stale)),
                    };
                }
                result
            });
        match result {
            Ok(mount) => Ok((mount, bodies)),
            Err(mut failure) => {
                if provisional
                    && !matches!(failure.rollback, DockExternalRollback::Failed(_))
                    && app.workspace.dock().tree(target.window()).is_none()
                {
                    failure.cleanup_error = driver.destroy_window(target.window()).err();
                }
                Err(failure)
            }
        }
    }

    fn decide(&mut self, permission: DockExternalAuthority) -> Result<DockExternalDecision, Error> {
        let service = self.service.upgrade().ok_or(Error::Stale)?;
        let mut service = service.try_borrow_mut().map_err(|_| Error::Busy)?;
        let app = service.app_mut();
        if matches!(permission, DockExternalAuthority::Commit(_)) {
            let transfer = self.transfer.as_ref().ok_or(Error::Stale)?;
            transfer.deck.validate(app)?;
            self.stamp(app, transfer.deck.source)?;
            if transfer.deck.source != transfer.deck.main {
                self.stamp(app, transfer.deck.main)?;
            }
        }
        app.workspace
            .resolve_dock_relocation(&mut self.controller, permission)
    }
}

impl State {
    fn record_pair(&mut self, pair: DockPublishedPair, bodies: &DockBodies) {
        #[cfg(any(feature = "gpui-test", feature = "real-os-scenario"))]
        {
            self.last_pair = Some(pair);
        }
        let service = self
            .service
            .upgrade()
            .expect("mounted service owns the callback");
        let service = service.borrow();
        let workspace = service.app().workspace();
        let source = pair.operation.source();
        let driver = self.mounts[&source].driver.clone();
        let retained = match pair.source {
            DockPublishedSource::Occupied(pin) => Some(pin),
            DockPublishedSource::Empty(_) => {
                self.mounts.remove(&source);
                None
            }
            _ => unreachable!("unknown published Dock source"),
        };
        for pin in [retained, Some(pair.target)].into_iter().flatten() {
            let window = pin.window;
            let layout = workspace
                .dock()
                .tree(window)
                .expect("committed occupied root");
            let spec = self
                .controller
                .projection(window)
                .expect("committed projection")
                .spec();
            let main_tab = self.mounts.get(&window).map_or(0, |old| old.main_tab);
            self.mounts.insert(
                window,
                MountedDock {
                    driver: driver.clone(),
                    pin,
                    published: Some(Rc::new(bodies.presented(window, layout, spec))),
                    pending: None,
                    main_tab,
                    dirty: true,
                    retry: false,
                    rollback: None,
                },
            );
        }
    }
}

impl Port {
    #[cfg(any(feature = "gpui-test", feature = "real-os-scenario"))]
    pub(crate) fn inspect<R>(
        &self,
        read: impl FnOnce(&SynvelisApp, Option<DockMountReceipt>, Option<DockPublishedPair>) -> R,
    ) -> R {
        let state = self.0.borrow();
        let service = state.service.upgrade().expect("sealed service");
        read(
            service.borrow().app(),
            state.transfer.as_ref().map(|t| t.receipt),
            state.last_pair,
        )
    }

    pub(crate) fn start(
        &self,
        deck: DeckMove,
        command: Option<(DeckAction, String)>,
    ) -> Result<(), DockExternalFailure> {
        let mut state = self.0.borrow_mut();
        if state.transfer.is_some() {
            return Err(Error::Busy.into());
        }
        let mut driver = state
            .mounts
            .get(&deck.source)
            .ok_or(Error::InvalidHost)?
            .driver
            .clone();
        let started = Instant::now();
        let service = state.service.upgrade().ok_or(Error::Stale)?;
        let mut service = service.borrow_mut();
        let app = service.app_mut();
        let (mount, bodies, command) = if let Some((action, id)) = command {
            let destination = deck.destination(action)?;
            let (mount, bodies) = state.prepare(app, &mut driver, deck, destination, None)?;
            (mount, bodies, Some(id))
        } else {
            if driver.refresh_dock_desktop(&floating()).is_err() {
                return Ok(());
            }
            let mut prepared = None;
            let Some(mount) = driver.begin_external_dock_drop(|driver, proposal: DockDrop| {
                let release = state
                    .controller
                    .validate_drop(app.workspace.dock(), proposal)?;
                if release.view() != secondary_view_instance() || release.source() != deck.source {
                    return Err(Error::Unsupported.into());
                }
                let destination = release.destination().clone();
                let (mount, bodies) =
                    state.prepare(app, driver, deck, destination, Some(release))?;
                prepared = Some(bodies);
                Ok(mount)
            })?
            else {
                return Ok(());
            };
            (
                mount,
                prepared.expect("accepted release prepared both bodies"),
                None,
            )
        };
        let receipt = mount.receipt();
        tracing::info!(operation = ?receipt.operation(), "native Dock pair prepared");
        let waiting = Waiting {
            mount,
            bodies,
            started,
            measured: command.is_none(),
        };
        state.transfer = Some(Transfer {
            deck,
            receipt,
            command,
            phase: Phase::Waiting(Box::new(waiting)),
        });
        Ok(())
    }

    pub(crate) fn busy(&self) -> bool {
        self.0.borrow().transfer.is_some()
    }

    pub(crate) fn reserved(&self, window: WindowId) -> bool {
        self.0
            .borrow()
            .transfer
            .as_ref()
            .is_some_and(|t| t.receipt.operation().target() == window)
    }

    /// Wait for real lifecycle delivery. A provisional window is deliberately
    /// a bare reservation until RF publishes the pair.
    pub(crate) fn advance(
        &self,
        windows: &BTreeMap<WindowId, bool>,
        driver: &mut dyn WindowDriver,
    ) {
        let mut state = self.0.borrow_mut();
        let Some(transfer) = state.transfer.as_ref() else {
            return;
        };
        let Phase::Waiting(waiting) = &transfer.phase else {
            return;
        };
        let op = transfer.receipt.operation();
        let endpoints = [op.source(), op.target()];
        let live = driver.windows();
        let unavailable = endpoints.into_iter().find(|id| !live.contains(id));
        let expired = waiting.started.elapsed() >= DEADLINE;
        if unavailable.is_none()
            && !expired
            && endpoints.iter().any(|w| windows.get(w) != Some(&true))
        {
            return;
        }
        let gpui = state
            .mounts
            .get(&op.source())
            .map(|mount| mount.driver.clone());
        let invalid = if let Some(window) = unavailable {
            Some(Error::WindowLost(window))
        } else if expired {
            Some(Error::Expired)
        } else if let Some(gpui) = &gpui {
            if waiting.measured {
                gpui.refresh_dock_desktop(&floating())
                    .err()
                    .map(Error::Driver)
            } else {
                None
            }
        } else {
            Some(Error::InvalidHost)
        };
        let transfer = state.transfer.as_mut().expect("waiting transfer");
        let Phase::Waiting(waiting) = std::mem::replace(&mut transfer.phase, Phase::Publishing)
        else {
            unreachable!()
        };
        let Waiting {
            mount,
            bodies,
            started,
            ..
        } = *waiting;
        if let Some(reason) = invalid {
            let transfer = state.transfer.take().expect("waiting transfer");
            let rollback = mount.cancel(|request| state.decide(request));
            if let Ok(Some(target)) = rollback
                && live.contains(&target)
                && let Err(error) = driver.destroy_window(target)
            {
                tracing::error!(%target, %error, "provisional Dock cleanup failed");
            }
            tracing::warn!(?op, ?rollback, %reason, "native Dock preparation cancelled");
            if let Some(id) = transfer.command {
                driver.post_event(
                    op.source(),
                    &super::Event::result_err(
                        id,
                        super::ErrorBody::new(super::codes::UNAVAILABLE, reason.to_string()),
                    ),
                );
            }
            return;
        }
        drop(state);
        let authority = Rc::downgrade(&self.0);
        let done = authority.clone();
        gpui.expect("validated source")
            .queue_external_dock_commit_with_receipt(
                mount,
                move || started.elapsed(),
                move |request| {
                    authority
                        .upgrade()
                        .ok_or(Error::Stale)?
                        .borrow_mut()
                        .decide(request)
                },
                move |result| {
                    let Some(port) = done.upgrade() else { return };
                    let mut state = port.borrow_mut();
                    if let Ok(pair) = result {
                        debug_assert_eq!(op, pair.operation);
                        state.record_pair(pair, &bodies);
                    }
                    state.transfer.as_mut().expect("queued transfer").phase =
                        Phase::Completed(result);
                },
            );
    }

    /// The completion callback cannot reenter the driver. Apply the UI half
    /// before the next event can dispatch input or refresh an individual host.
    pub(crate) fn finish(&self, driver: &mut dyn WindowDriver) -> Option<Published> {
        let mut state = self.0.borrow_mut();
        if !matches!(state.transfer.as_ref()?.phase, Phase::Completed(_)) {
            return None;
        }
        let transfer = state.transfer.take()?;
        let Phase::Completed(result) = transfer.phase else {
            unreachable!()
        };
        let operation = transfer.receipt.operation();
        let pair = match result {
            Ok(pair) => pair,
            Err(error) => {
                tracing::warn!(?operation, ?error, "native Dock publication rejected");
                if error.cleanup_error.is_some()
                    && let Some(window) = error.cleanup_window()
                    && driver.windows().contains(&window)
                    && let Err(retry) = driver.destroy_window(window)
                {
                    tracing::error!(%window, %retry, "provisional Dock cleanup failed");
                }
                if let Some(id) = transfer.command {
                    driver.post_event(
                        operation.source(),
                        &super::Event::result_err(
                            id,
                            super::ErrorBody::new(super::codes::UNAVAILABLE, error.to_string()),
                        ),
                    );
                }
                return None;
            }
        };
        let service = state.service.upgrade()?;
        let mut service = service.borrow_mut();
        let app = service.app_mut();
        let binding = app.publish_dock_move(&secondary_view_id(), pair.report, false);
        if let Some(id) = transfer.command {
            driver.post_event(
                operation.source(),
                &super::Event::result_ok(id, binding.clone()),
            );
        }
        let main_host = &state.mounts[&transfer.deck.main];
        let main = main_host.pin;
        let driver = main_host.driver.clone();
        tracing::info!(?operation, view_id = %secondary_view_id(), from = %operation.source(),
            to = %operation.target(), source = ?pair.source, target = ?pair.target,
            generation = ?binding["generation"], "native Dock pair published");
        Some(Published {
            pair,
            binding,
            main,
            driver,
        })
    }
}
