//! Native shell routing for a finite product two-tab composite. Both
//! the ordinary and external-test loops call the same projection path.
use ruviform_ui::{
    WindowDriver, WindowId,
    ipc::{Event, Intent},
};
use ruviform_ui_gpui::{GpuiDriver, ViewMountPin};
use serde_json::json;

use super::NativeShell;
use crate::{
    dock_screen::{OP, Request, Routed},
    screens::{MountSpec, PendingMount},
};

impl NativeShell {
    /// Record the actual host pin supplied by composition. A composite
    /// never guesses its physical host from its logical tabs.
    pub fn install_dock_host(&mut self, driver: GpuiDriver, pin: ViewMountPin) {
        self.dock_port.install(driver, pin);
    }

    /// Whether this mount's physical window is reserved for the finite
    /// main/Secondary Dock projection. Individual spec pushes must not
    /// overwrite the combined root, even during its first attach.
    #[must_use]
    pub fn is_composite_dock_mount(&self, window: WindowId, mounts: &[PendingMount]) -> bool {
        if !self.dock_port.registered(window) {
            return false;
        }
        let views: Vec<_> = mounts
            .iter()
            .filter(|mount| mount.window == window)
            .collect();
        views.len() == 2
            && views.iter().any(|m| matches!(m.spec_kind, MountSpec::Main))
            && views
                .iter()
                .any(|m| matches!(m.spec_kind, MountSpec::Secondary))
    }

    /// Refresh a composite once after both logical views attached and
    /// after data changes. Actual GPUI acknowledgment, not queue
    /// acceptance, publishes the new route map.
    pub fn refresh_composite_dock_mounts(
        &mut self,
        mounts: &[PendingMount],
        dirty: bool,
        driver: &mut dyn WindowDriver,
    ) {
        let windows: std::collections::BTreeSet<_> = mounts.iter().map(|m| m.window).collect();
        for window in windows {
            if let Some((request, id)) = self.dock_port.take_rollback(window) {
                let detail = self.call_native_dock(window, request, driver).map_or_else(
                    |e| format!("Dock projection rejected; model rollback unconfirmed: {e}"),
                    |()| "Dock renderer rejected selection; prior layout restored".into(),
                );
                Self::reject_view_command(driver, window, id, detail);
            }
            if !self.is_composite_dock_mount(window, mounts)
                || !mounts
                    .iter()
                    .filter(|m| m.window == window)
                    .all(|m| m.attached && self.view_window(&m.view_id) == Some(window))
                || !self.is_ready(window)
                || !self.dock_port.begin_refresh(window, dirty)
            {
                continue;
            }
            if let Err(error) = self
                .call_native_dock(window, Request::Refresh { window }, driver)
                .and_then(|()| self.dock_port.submit_staged(window, None))
            {
                tracing::warn!(%error,%window,"combined Dock projection rejected");
            }
        }
    }

    fn call_native_dock(
        &mut self,
        window: WindowId,
        request: Request,
        driver: &mut dyn WindowDriver,
    ) -> Result<(), String> {
        self.dock_port.request(request)?;
        self.teardown_seq += 1;
        let id = format!("shell-dock-projection-{}", self.teardown_seq);
        let mut result = Err("native Dock service returned no result".into());
        for routed in self
            .rt
            .dispatch_window_intent(window, Intent::new(&id, OP, json!({})))
        {
            if let Event::Result {
                id: reply,
                ok,
                error,
                ..
            } = &routed.event
                && reply == &id
            {
                result = if *ok {
                    Ok(())
                } else {
                    Err(error
                        .as_ref()
                        .map_or_else(|| "Dock request rejected".into(), |e| e.message.clone()))
                };
            } else {
                self.post_routed(&routed, driver);
            }
        }
        self.dock_port.clear_request();
        result
    }

    // B1 does not pretend that the old individual-spec saga is an
    // atomic transfer of a multi-view root. The standalone Detach path
    // remains available; B2 will connect the external-authority pair.
    pub(super) fn reject_unwired_composite_move(
        &self,
        origin: WindowId,
        intent: &Intent,
        driver: &mut dyn WindowDriver,
    ) -> bool {
        let source = intent.params["view_id"]
            .as_str()
            .and_then(|v| self.view_window(v));
        let target = intent.params["window_id"]
            .as_str()
            .and_then(super::parse_window_id_str);
        let composite_source = source.is_some_and(|w| self.dock_port.has_projection(w));
        let composite_target = target.is_some_and(|w| self.dock_port.has_projection(w));
        let blocked = (intent.op.starts_with("syn.window.dock_")
            && (composite_source || composite_target))
            || (composite_source
                && matches!(intent.op.as_str(), "syn.view.detach" | "syn.view.close"))
            || (composite_source && intent.op == "syn.view.attach" && source != target);
        if blocked {
            Self::reject_view_command(
                driver,
                origin,
                intent.id.clone(),
                "cross-window composite Dock transfer is not connected yet".into(),
            );
        }
        blocked
    }

    pub(super) fn route_composite_dock(
        &mut self,
        window: WindowId,
        mut intent: Intent,
        driver: &mut dyn WindowDriver,
    ) -> Option<Intent> {
        if !self.dock_port.has_projection(window) {
            return Some(intent);
        }
        let command_id = intent.params["command_id"].as_str().map(str::to_owned);
        if command_id.as_deref() != Some(intent.id.as_str()) {
            Self::reject_view_command(
                driver,
                window,
                intent.id,
                "Dock command envelope id mismatch".into(),
            );
            return None;
        }
        let routed = self.dock_port.route(window, &mut intent.params);
        match routed {
            Ok(Routed::Product { revision, view }) => {
                match self.call_native_dock(
                    window,
                    Request::Verify {
                        window,
                        revision,
                        view,
                    },
                    driver,
                ) {
                    Ok(()) => {
                        tracing::debug!(%window, %view, "native Dock verified logical command origin");
                        Some(intent)
                    }
                    Err(error) => {
                        Self::reject_view_command(driver, window, intent.id, error);
                        None
                    }
                }
            }
            Ok(Routed::Selection(command)) => {
                let result = self
                    .call_native_dock(
                        window,
                        Request::Select {
                            window,
                            intent: command,
                        },
                        driver,
                    )
                    .and_then(|()| self.dock_port.submit_staged(window, command_id));
                if let Err(error) = result {
                    Self::reject_view_command(driver, window, intent.id, error);
                }
                None
            }
            Err(error) => {
                Self::reject_view_command(driver, window, intent.id, error);
                None
            }
        }
    }
}
