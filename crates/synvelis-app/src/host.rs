//! In-memory workspace window ports. Real native windows and UI
//! notifications are owned by the GPUI driver. These hosts are
//! ready synchronously, so typed events are recorded only for live windows.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ruviform_ui::UiError;
use ruviform_ui::ipc::Event;
use ruviform_ui::window::{CloseDecision, MonitorInfo, WindowConfig, WindowHandle, WindowId};

#[cfg(test)]
mod monitor_tests;

/// The one [`WindowId`] the shell claims.
const SHELL_WINDOW: u64 = 1;

/// Single-window [`WindowHandle`] for the product shell.
#[derive(Debug)]
pub struct ShellWindowHost {
    window: WindowId,
    // Driver-owned desktop facts outlive an individual project/workspace.
    pub(crate) displays: Rc<RefCell<Vec<MonitorInfo>>>,
    events: Vec<Event>,
    close_requested: bool,
    destroyed: bool,
    exited: bool,
}

impl ShellWindowHost {
    /// A fresh shell host claiming [`SHELL_WINDOW`].
    ///
    /// # Panics
    /// If `SHELL_WINDOW` were changed to a zero `u64` (the constant is a
    /// nonzero literal, so this cannot happen in practice).
    #[must_use]
    pub fn new() -> Self {
        Self {
            // SHELL_WINDOW is a nonzero literal — infallible.
            window: WindowId::new(SHELL_WINDOW).expect("SHELL_WINDOW must be nonzero"),
            displays: Rc::default(),
            events: Vec::new(),
            close_requested: false,
            destroyed: false,
            exited: false,
        }
    }

    // A project switch resets logical window state, not the physical desktop.
    pub(crate) fn fresh_for_project(&self) -> Self {
        Self {
            displays: Rc::clone(&self.displays),
            ..Self::new()
        }
    }

    /// The [`WindowId`] this host manages.
    #[must_use]
    pub const fn window(&self) -> WindowId {
        self.window
    }

    /// Typed events delivered to the live shell key, in order.
    #[must_use]
    pub fn event_log(&self) -> &[Event] {
        &self.events
    }

    /// Whether [`WindowHandle::request_close`] was invoked.
    #[must_use]
    pub const fn close_requested(&self) -> bool {
        self.close_requested
    }

    /// Whether [`WindowHandle::exit`] was invoked.
    #[must_use]
    pub const fn exited(&self) -> bool {
        self.exited
    }
}

impl Default for ShellWindowHost {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowHandle for ShellWindowHost {
    fn post_event(&mut self, window: WindowId, event: &Event) {
        if window == self.window && !self.destroyed {
            self.events.push(event.clone());
        }
    }

    fn resize(&mut self, _window: WindowId, _width: u32, _height: u32) -> Result<(), UiError> {
        Ok(())
    }

    fn focus(&mut self, _window: WindowId, _focused: bool) -> Result<(), UiError> {
        Ok(())
    }

    fn create_window(&mut self, _config: &WindowConfig) -> Result<WindowId, UiError> {
        Err(UiError::backend_unavailable(
            "use the native driver to create platform windows",
        ))
    }

    fn request_close(&mut self, _window: WindowId) {
        self.close_requested = true;
    }

    fn respond_close(
        &mut self,
        _window: WindowId,
        _decision: CloseDecision,
    ) -> Result<(), UiError> {
        Ok(())
    }

    fn destroy_window(&mut self, window: WindowId) -> Result<(), UiError> {
        if window == self.window {
            self.destroyed = true;
            Ok(())
        } else {
            Err(UiError::host(format!("unknown window: {window:?}")))
        }
    }

    fn windows(&self) -> Vec<WindowId> {
        if self.destroyed {
            Vec::new()
        } else {
            vec![self.window]
        }
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        self.displays.borrow().clone()
    }

    fn exit(&mut self) {
        self.exited = true;
    }
}

/// Multi-window [`WindowHandle`] for headless SV#113 verification.
///
/// Unlike [`ShellWindowHost`] — which honestly reports
/// [`UiError::BackendUnavailable`] from `create_window` because the
/// workspace port owns one logical shell key — this host tracks
/// an arbitrary set of window identities in memory, so the
/// `WorkspaceManager` dock contract (create / spawn / detach /
/// reattach / transfer / close / destroy) can be exercised end to end
/// without an OS window. It is the headless reference implementation
/// of the multi-window semantics the real GPUI backend must honour;
/// nothing here reaches a platform.
///
/// `WindowId`s are issued from a monotonic counter starting at `1`
/// and are never reused after destroy, per the [`WindowId`] contract.
/// Host calls are recorded in the public fields so tests can assert
/// what the workspace asked the host to do; fire-and-forget calls
/// (`post_event`, `request_close`) record only live destinations, matching
/// the [`WindowHandle`] delivery-safety contract.
#[derive(Debug, Default)]
pub struct HeadlessWindowHost {
    /// Next raw id to issue — monotonic, never reused.
    next: u64,
    /// Currently living windows.
    live: BTreeSet<WindowId>,
    /// When `true`, `create_window` fails — failure-injection for
    /// rollback-path tests (`detach_to_new_window` cleanup etc.).
    pub fail_create: bool,
    /// `create_window` configs, in creation order.
    pub created: Vec<(WindowId, WindowConfig)>,
    /// Typed events delivered to a live window, in order. Messages to
    /// unknown or destroyed windows are silently dropped per the
    /// [`WindowHandle`] delivery-safety contract, so they never appear
    /// here.
    pub events: Vec<(WindowId, Event)>,
    /// `resize` calls, in order.
    pub resizes: Vec<(WindowId, u32, u32)>,
    /// `focus` calls, in order.
    pub focuses: Vec<(WindowId, bool)>,
    /// `request_close` calls, in order.
    pub close_requests: Vec<WindowId>,
    /// `respond_close` decisions, in order.
    pub close_decisions: Vec<(WindowId, CloseDecision)>,
    /// Window removals (`destroy_window` or approved close), in order.
    pub destroys: Vec<WindowId>,
    /// Monitors reported by `monitors()`.
    pub monitors: Vec<MonitorInfo>,
    /// Whether `exit` was called.
    pub exited: bool,
}

impl HeadlessWindowHost {
    /// A host reporting `monitors` from [`WindowHandle::monitors`].
    #[must_use]
    pub fn with_monitors(monitors: Vec<MonitorInfo>) -> Self {
        Self {
            monitors,
            ..Self::default()
        }
    }
}

impl WindowHandle for HeadlessWindowHost {
    fn post_event(&mut self, window: WindowId, event: &Event) {
        if self.live.contains(&window) {
            self.events.push((window, event.clone()));
        }
    }

    fn resize(&mut self, window: WindowId, width: u32, height: u32) -> Result<(), UiError> {
        if !self.live.contains(&window) {
            return Err(UiError::host(format!("unknown window {window}")));
        }
        self.resizes.push((window, width, height));
        Ok(())
    }

    fn focus(&mut self, window: WindowId, focused: bool) -> Result<(), UiError> {
        if !self.live.contains(&window) {
            return Err(UiError::host(format!("unknown window {window}")));
        }
        self.focuses.push((window, focused));
        Ok(())
    }

    fn create_window(&mut self, config: &WindowConfig) -> Result<WindowId, UiError> {
        if self.fail_create {
            return Err(UiError::BackendUnavailable {
                message: format!("injected create failure: {}", config.title),
            });
        }
        self.next += 1;
        let id = WindowId::new(self.next)
            .ok_or_else(|| UiError::internal("window id counter wrapped"))?;
        self.live.insert(id);
        self.created.push((id, config.clone()));
        Ok(id)
    }

    fn request_close(&mut self, window: WindowId) {
        if self.live.contains(&window) {
            self.close_requests.push(window);
        }
    }

    fn respond_close(&mut self, window: WindowId, decision: CloseDecision) -> Result<(), UiError> {
        if !self.live.contains(&window) {
            return Err(UiError::host(format!("unknown window {window}")));
        }
        self.close_decisions.push((window, decision));
        if decision == CloseDecision::Approve {
            self.live.remove(&window);
            self.destroys.push(window);
        }
        Ok(())
    }

    fn destroy_window(&mut self, window: WindowId) -> Result<(), UiError> {
        if !self.live.remove(&window) {
            return Err(UiError::host(format!("unknown window {window}")));
        }
        self.destroys.push(window);
        Ok(())
    }

    fn windows(&self) -> Vec<WindowId> {
        self.live.iter().copied().collect()
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        self.monitors.clone()
    }

    fn exit(&mut self) {
        self.exited = true;
    }
}
