//! Finite product Dock composition for the main and Secondary views.
//! The real `WorkspaceManager` owns every Dock tree. This module holds
//! only the projection's command routing metadata and staged resources.

mod relocation;
pub(crate) use relocation::{DeckMove, Published};

use crate::SynvelisApp;
use ruviform_ui::{
    behavior::CommandIntent,
    ipc::{ErrorBody, Event, codes},
    view::{TAB_SELECT_ACTION, TABLE_SELECT_ACTION},
};
use ruviform_ui_gpui::{GpuiDriver, ViewMountPin};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use ruviform_ui::window::WindowHandle;
use ruviform_ui::{
    DockExternalRelocator, DockNode, DockProjection, DockView, ViewInstanceId, WindowDriver,
    WindowId,
    view::{ComponentKey, ComponentSpec, ViewSpec},
};
use synvelis_workspace::WorkspaceManager;

use crate::screens::{
    DeckAction, MainScreenState, deck_screen_spec, main_screen_spec, main_view_instance,
    secondary_view_instance,
};

/// One product logical control rendered under a scoped host binding.
/// The logical target is never modified by projection composition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScopedControl {
    pub(crate) view: ViewInstanceId,
    pub(crate) original: String,
    pub(crate) target: String,
    allowed: Allowed,
}

#[derive(Debug, Clone, PartialEq)]
enum Allowed {
    Gesture,
    Action {
        action: String,
        parameters: Parameters,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum Parameters {
    // Tabs, table selection and text input validate their typed payload
    // at the authoritative product action boundary.
    Dynamic,
    // Buttons must carry precisely the rendered parameters, including
    // the absence of parameters.
    Exact(Option<Value>),
}

type Routes = BTreeMap<String, ScopedControl>;

struct BodyScope {
    view: ViewInstanceId,
    revision: u64,
    routes: Routes,
    duplicate: bool,
}

impl BodyScope {
    fn binding(&mut self, original: &str, target: &str, allowed: Allowed) -> String {
        let scoped = format!("syn.dock.{}:{}:{original}", self.view, self.revision);
        self.duplicate |= self
            .routes
            .insert(
                scoped.clone(),
                ScopedControl {
                    view: self.view,
                    original: original.into(),
                    target: target.into(),
                    allowed,
                },
            )
            .is_some();
        scoped
    }

    // Noninteractive keys can stay stable for the main view: its
    // Picture ImageSlot and existing painted component observations
    // retain their native component identity. Secondary passive keys
    // occupy their own namespace, including status and appearance.
    fn passive(&self, key: &mut ComponentKey) {
        if self.view == secondary_view_instance() {
            key.0 = format!("syn.dock.{}:{}", self.view, key.0);
        }
    }

    fn action(
        &mut self,
        key: &mut ComponentKey,
        target: &str,
        action: &str,
        parameters: Parameters,
    ) {
        let scoped = self.binding(
            &key.0,
            target,
            Allowed::Action {
                action: action.into(),
                parameters,
            },
        );
        key.0 = scoped;
    }

    fn component(&mut self, component: &mut ComponentSpec) -> Result<(), &'static str> {
        match component {
            ComponentSpec::Panel(p) => {
                self.passive(&mut p.key);
                for child in &mut p.children {
                    self.component(child)?;
                }
            }
            ComponentSpec::Split(p) => {
                self.passive(&mut p.key);
                for child in &mut p.children {
                    self.component(child)?;
                }
            }
            ComponentSpec::Tabs(t) => {
                if let Some(selection) = &t.selection {
                    self.action(
                        &mut t.key,
                        &selection.target,
                        TAB_SELECT_ACTION,
                        Parameters::Dynamic,
                    );
                } else {
                    self.passive(&mut t.key);
                }
                for tab in &mut t.tabs {
                    self.passive(&mut tab.key);
                    self.component(&mut tab.child)?;
                }
            }
            ComponentSpec::Fader(c)
            | ComponentSpec::Knob(c)
            | ComponentSpec::Seek(c)
            | ComponentSpec::Toggle(c) => {
                let original = c.control_id.clone().unwrap_or_else(|| c.key.0.clone());
                if let Some(target) = &c.target {
                    c.control_id = Some(self.binding(&original, target, Allowed::Gesture));
                } else {
                    return Err("a product Dock value control must name its real target");
                }
                self.passive(&mut c.key);
            }
            ComponentSpec::Button(b) => {
                self.action(
                    &mut b.key,
                    &b.target,
                    &b.action,
                    Parameters::Exact(b.params.clone()),
                );
            }
            ComponentSpec::Input(i) => {
                self.action(&mut i.key, &i.target, &i.action, Parameters::Dynamic);
            }
            ComponentSpec::Table(t) => {
                if let Some(selection) = &t.selection {
                    self.action(
                        &mut t.key,
                        &selection.target,
                        TABLE_SELECT_ACTION,
                        Parameters::Dynamic,
                    );
                } else {
                    self.passive(&mut t.key);
                }
            }
            ComponentSpec::Label(l) => self.passive(&mut l.key),
            ComponentSpec::Waveform(w) => self.passive(&mut w.key),
            ComponentSpec::Meter(m) => self.passive(&mut m.key),
            ComponentSpec::TimeAxis(t) => self.passive(&mut t.key),
            ComponentSpec::Spectrogram(s) => self.passive(&mut s.key),
            ComponentSpec::ImageSlot(s) => self.passive(&mut s.key),
            // B1 is ordinary main/Secondary only; do not invent support
            // for a native surface, an embedded Dock tree or a text-area
            // draft whose instance lifetime is not part of this slice.
            _ => return Err("unsupported component in product Dock body"),
        }
        Ok(())
    }
}

struct DockBodies {
    revision: u64,
    definitions: BTreeMap<ViewInstanceId, DockView>,
    routes: Routes,
}

impl DockBodies {
    fn build<H: WindowHandle>(
        workspace: &WorkspaceManager<H>,
        views: &[ViewInstanceId],
        state: &MainScreenState,
        revision: u64,
        main_tab: usize,
        action: DeckAction,
    ) -> Result<Self, String> {
        let mut definitions = BTreeMap::new();
        let mut routes = BTreeMap::new();
        for &view in views {
            let mut spec = if view == main_view_instance() {
                main_screen_spec(state)
            } else if view == secondary_view_instance() {
                deck_screen_spec(state, action)
            } else {
                return Err("unsupported product Dock view".into());
            };
            let title = workspace
                .descriptor(view)
                .map_err(|e| e.to_string())?
                .title
                .clone();
            if view == main_view_instance()
                && let ComponentSpec::Panel(panel) = &mut spec.root
                && let Some(ComponentSpec::Tabs(tabs)) = panel
                    .children
                    .iter_mut()
                    .find(|c| c.key().0 == "screen.tabs")
            {
                tabs.active = main_tab.min(tabs.tabs.len().saturating_sub(1));
            }
            let mut scope = BodyScope {
                view,
                revision,
                routes: BTreeMap::new(),
                duplicate: false,
            };
            scope.component(&mut spec.root).map_err(str::to_owned)?;
            if scope.duplicate {
                return Err("duplicate product Dock control".into());
            }
            routes.extend(scope.routes);
            definitions.insert(
                view,
                DockView {
                    title,
                    body: spec.root,
                },
            );
        }
        Ok(Self {
            revision,
            definitions,
            routes,
        })
    }

    fn lookup(&self, view: ViewInstanceId) -> Option<DockView> {
        self.definitions.get(&view).cloned()
    }

    fn unchanged(&self, published: &PresentedDock) -> bool {
        let ComponentSpec::DockTabs { tabs, .. } = &published.spec.root else {
            return false;
        };
        self.revision == published.revision
            && published.layout.views().zip(&tabs.tabs).all(|(view, tab)| {
                self.definitions.get(&view).is_some_and(|definition| {
                    definition.title == tab.title && definition.body == *tab.child
                })
            })
    }

    fn presented(
        &self,
        window: WindowId,
        layout: &ruviform_ui::DockTree,
        spec: &ViewSpec,
    ) -> PresentedDock {
        let DockNode::Tabs { views, active } = layout.root() else {
            unreachable!("only the main and deck tab leaf can be prepared")
        };
        PresentedDock {
            window,
            active: views[*active],
            revision: self.revision,
            layout: layout.clone(),
            spec: spec.clone(),
            routes: self
                .routes
                .iter()
                .filter(|(_, control)| views.contains(&control.view))
                .map(|(key, route)| (key.clone(), route.clone()))
                .collect(),
        }
    }
}

pub(crate) struct PresentedDock {
    window: WindowId,
    active: ViewInstanceId,
    revision: u64,
    layout: ruviform_ui::DockTree,
    spec: ViewSpec,
    routes: Routes,
}

impl PresentedDock {
    fn spec(&self) -> &ViewSpec {
        &self.spec
    }

    pub(crate) fn resolve(&self, binding: &str, target: &str) -> Option<&ScopedControl> {
        self.routes
            .get(binding)
            .filter(|route| route.view == self.active && route.target == target)
    }

    pub(crate) fn binding_for_target(&self, view: ViewInstanceId, target: &str) -> Option<&str> {
        self.routes.iter().find_map(|(binding, route)| {
            (route.view == view && route.original == target && route.target == target)
                .then_some(binding.as_str())
        })
    }

    fn replay(
        &self,
        projections: &BTreeMap<(ViewInstanceId, String), Event>,
        driver: &mut dyn WindowDriver,
        initial: bool,
    ) {
        for ((view, target), event) in projections {
            if (initial || self.active == *view)
                && let Some(scoped) = self.binding_for_target(*view, target)
            {
                let mut event = event.clone();
                if let Event::Notify { data, .. } = &mut event {
                    data["control_id"] = Value::from(scoped);
                }
                driver.post_event(self.window, &event);
            }
        }
    }
}

fn decode_selection(
    body: &serde_json::Map<String, Value>,
    expect_receipt: bool,
) -> Result<CommandIntent, String> {
    if !expect_receipt
        || body.get("kind").and_then(Value::as_str) != Some("action")
        || body.get("action").and_then(Value::as_str) != Some(TAB_SELECT_ACTION)
        || !body
            .get("params")
            .and_then(Value::as_object)
            .is_some_and(|p| p.len() == 1 && p.contains_key("index"))
        || !body.keys().all(|k| {
            matches!(
                k.as_str(),
                "kind"
                    | "target"
                    | "control_id"
                    | "sequence"
                    | "origin_view"
                    | "action"
                    | "source"
                    | "params"
            )
        })
    {
        return Err("malformed Dock selection action".into());
    }

    serde_json::from_value(Value::Object(body.clone())).map_err(|e| e.to_string())
}

fn restore_selection(
    app: &mut SynvelisApp,
    window: WindowId,
    previous: ViewInstanceId,
    failed: &PresentedDock,
    projection: &DockProjection,
) -> Result<Value, ErrorBody> {
    let invalid = |detail| ErrorBody::new(codes::INVALID_PARAMS, detail);
    if app.workspace.dock().tree(window) != Some(&failed.layout) {
        return Err(invalid("Dock selection rollback lost its original layout"));
    }
    let DockNode::Tabs { views, .. } = failed.layout.root() else {
        return Err(invalid("no old tab leaf"));
    };
    let index = views
        .iter()
        .position(|view| *view == previous)
        .ok_or_else(|| invalid("old selected view missing"))?;
    let ComponentSpec::DockTabs { tabs, .. } = &failed.spec().root else {
        return Err(invalid("old projected leaf missing"));
    };
    let intent = CommandIntent::Action {
        target: tabs
            .selection
            .as_ref()
            .ok_or_else(|| invalid("selection disabled"))?
            .target
            .clone(),
        control_id: tabs.key.0.clone(),
        sequence: 1,
        origin_view: None,
        action: TAB_SELECT_ACTION.into(),
        source: None,
        params: Some(json!({"index":index})),
    };
    if app
        .workspace
        .select_dock_projection(projection, &intent)
        .map_err(|e| ErrorBody::new(codes::INVALID_PARAMS, e.to_string()))?
        != Some(previous)
    {
        return Err(invalid("Dock selection rollback unconfirmed"));
    }
    Ok(json!({"restored":true}))
}

fn verify_authority(
    app: &SynvelisApp,
    window: WindowId,
    published: Option<&PresentedDock>,
    revision: u64,
    view: ViewInstanceId,
) -> Result<Value, ErrorBody> {
    let valid = published.is_some_and(|p| {
        p.revision == revision
            && p.active == view
            && app.workspace.dock().tree(window) == Some(&p.layout)
            && app.workspace.dock().owner_of(view) == Some(window)
    });
    if valid {
        Ok(json!({"verified":true}))
    } else {
        Err(ErrorBody::new(
            codes::INVALID_PARAMS,
            "stale Dock command authority",
        ))
    }
}

pub(crate) const OP: &str = "syn.window.native_dock_projection";

pub(crate) enum Request {
    Refresh {
        window: WindowId,
    },
    Select {
        window: WindowId,
        intent: CommandIntent,
    },
    Verify {
        window: WindowId,
        revision: u64,
        view: ViewInstanceId,
    },
    Restore {
        window: WindowId,
        previous: ViewInstanceId,
        failed: Rc<PresentedDock>,
    },
}

impl Request {
    fn window(&self) -> WindowId {
        match self {
            Self::Refresh { window }
            | Self::Select { window, .. }
            | Self::Verify { window, .. }
            | Self::Restore { window, .. } => *window,
        }
    }
}

struct MountedDock {
    driver: GpuiDriver,
    pin: ViewMountPin,
    published: Option<Rc<PresentedDock>>,
    pending: Option<Rc<PresentedDock>>,
    // The logical main's nested tabs are local UI state, not an
    // additional layout authority. Preserve selection on scope refresh.
    main_tab: usize,
    dirty: bool,
    retry: bool,
    rollback: Option<Rollback>,
}

struct Rollback {
    previous: ViewInstanceId,
    failed: Rc<PresentedDock>,
    receipt: String,
}

struct State {
    controller: DockExternalRelocator,
    service: std::rc::Weak<RefCell<crate::AppService>>,
    transfer: Option<relocation::Transfer>,
    #[cfg(any(feature = "gpui-test", feature = "real-os-scenario"))]
    last_pair: Option<ruviform_ui_gpui::DockPublishedPair>,
    mounts: BTreeMap<WindowId, MountedDock>,
    next_revision: u64,
    request: Option<Request>,
    // Only service projection builds may set this temporary result.
    staged: Option<Rc<PresentedDock>>,
    projections: BTreeMap<(ViewInstanceId, String), Event>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            controller: DockExternalRelocator::new("synvelis").with_interaction_limits(|_, _| None),
            service: std::rc::Weak::new(),
            transfer: None,
            #[cfg(any(feature = "gpui-test", feature = "real-os-scenario"))]
            last_pair: None,
            mounts: BTreeMap::new(),
            next_revision: 0,
            request: None,
            staged: None,
            projections: BTreeMap::new(),
        }
    }
}

impl State {
    fn revision(&mut self) -> Result<u64, String> {
        self.next_revision = self
            .next_revision
            .checked_add(1)
            .ok_or("Dock scope exhausted")?;
        Ok(self.next_revision)
    }

    fn refresh(
        &mut self,
        app: &mut SynvelisApp,
        window: WindowId,
        main_tab: usize,
        published: Option<&Rc<PresentedDock>>,
    ) -> Result<Rc<PresentedDock>, String> {
        let layout = app
            .workspace
            .dock()
            .tree(window)
            .ok_or("no live Dock layout")?
            .clone();
        let DockNode::Tabs { views, .. } = layout.root() else {
            return Err("unsupported product Dock layout".into());
        };
        let action = if views.contains(&main_view_instance()) {
            DeckAction::Detach
        } else {
            DeckAction::Redock
        };
        let old = published.filter(|p| p.layout == layout);
        let revision = if let Some(old) = old {
            old.revision
        } else {
            self.revision()?
        };
        let source = app.main_screen_cell();
        let build = |app: &SynvelisApp, revision| {
            DockBodies::build(
                &app.workspace,
                views,
                &source.borrow(),
                revision,
                main_tab,
                action,
            )
        };
        let mut bodies = build(app, revision)?;
        if let Some(old) = old {
            // A fresh SDK projection consumes a drag generation. Leave an
            // unchanged painted leaf and any capture on it alone.
            if bodies.unchanged(old)
                && self
                    .controller
                    .projection(window)
                    .is_some_and(|p| p.spec() == old.spec())
            {
                return Ok(old.clone());
            }
            if old.routes != bodies.routes {
                app.ui.controls.cancel_hidden_view_gestures(
                    app.workspace.session_mut(),
                    &format!("view-{}", old.active.get()),
                );
                app.ui_pump();
                bodies = build(app, self.revision()?)?;
            }
        }
        let projection = self
            .controller
            .project(app.workspace.dock(), window, |view| bodies.lookup(view))
            .map_err(|e| e.to_string())?
            .ok_or("Dock projection disappeared")?;
        Ok(Rc::new(bodies.presented(
            window,
            &layout,
            projection.spec(),
        )))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Port(Rc<RefCell<State>>);

// RF needs a synchronous borrow of the same AppService that UiRuntime owns.
struct MountedService(Rc<RefCell<crate::AppService>>);

impl ruviform_ui::Service for MountedService {
    fn ops(&self) -> &'static [ruviform_ui::OpInfo] {
        crate::OPS
    }

    fn call(
        &mut self,
        op: &str,
        params: &Value,
        ctx: &mut ruviform_ui::ServiceContext<'_>,
    ) -> Result<ruviform_ui::CallOutcome, ErrorBody> {
        self.0.borrow_mut().call(op, params, ctx)
    }
}

pub(crate) enum Routed {
    Product { revision: u64, view: ViewInstanceId },
    Selection(CommandIntent),
}

impl Port {
    pub(crate) fn bind(
        &self,
        service: crate::AppService,
    ) -> (
        impl ruviform_ui::Service + 'static,
        std::rc::Weak<RefCell<crate::AppService>>,
    ) {
        let service = Rc::new(RefCell::new(service.with_dock_port(self.clone())));
        let owner = Rc::downgrade(&service);
        self.0.borrow_mut().service = owner.clone();
        (MountedService(service), owner)
    }

    pub(crate) fn install(&self, driver: GpuiDriver, pin: ViewMountPin) {
        self.0.borrow_mut().mounts.insert(
            pin.window,
            MountedDock {
                driver,
                pin,
                published: None,
                pending: None,
                main_tab: 0,
                dirty: true,
                retry: false,
                rollback: None,
            },
        );
    }

    pub(crate) fn retire(&self, window: WindowId) {
        self.0.borrow_mut().mounts.remove(&window);
    }

    pub(crate) fn has_projection(&self, window: WindowId) -> bool {
        self.0
            .borrow()
            .mounts
            .get(&window)
            .is_some_and(|mount| mount.published.is_some() || mount.pending.is_some())
    }

    pub(crate) fn registered(&self, window: WindowId) -> bool {
        self.0.borrow().mounts.contains_key(&window)
    }

    pub(crate) fn begin_refresh(&self, window: WindowId, dirty: bool) -> bool {
        let mut state = self.0.borrow_mut();
        let busy = state.transfer.is_some();
        let Some(mount) = state.mounts.get_mut(&window) else {
            return false;
        };
        if dirty {
            mount.dirty = true;
            mount.retry = false;
        }
        !busy
            && mount.pending.is_none()
            && mount.driver.dock_preview().is_none()
            && std::mem::take(&mut mount.dirty)
    }

    pub(crate) fn request(&self, request: Request) -> Result<(), String> {
        let mut state = self.0.borrow_mut();
        if state.request.is_some() {
            return Err("Dock projection service busy".into());
        }
        state.request = Some(request);
        Ok(())
    }

    pub(crate) fn take_rollback(&self, window: WindowId) -> Option<(Request, String)> {
        let pending = self
            .0
            .borrow_mut()
            .mounts
            .get_mut(&window)?
            .rollback
            .take()?;
        Some((
            Request::Restore {
                window,
                previous: pending.previous,
                failed: pending.failed,
            },
            pending.receipt,
        ))
    }

    pub(crate) fn clear_request(&self) {
        self.0.borrow_mut().request = None;
    }

    pub(crate) fn build_service(
        &self,
        app: &mut SynvelisApp,
        origin: Option<WindowId>,
        params: &Value,
    ) -> Result<Value, ErrorBody> {
        let invalid = |detail| ErrorBody::new(codes::INVALID_PARAMS, detail);
        if params != &json!({}) {
            return Err(invalid("native Dock request has no public parameters"));
        }
        let mut state = self.0.borrow_mut();
        let request = state
            .request
            .take()
            .ok_or_else(|| invalid("no bound native Dock request"))?;
        let window = request.window();
        if origin != Some(window) {
            return Err(invalid("foreign Dock request window"));
        }
        let mount = state
            .mounts
            .get(&window)
            .ok_or_else(|| invalid("no native Dock host"))?;
        let published = mount.published.clone();
        let main_tab = mount.main_tab;
        if let Request::Restore {
            previous, failed, ..
        } = &request
        {
            let projection = state
                .controller
                .projection(window)
                .ok_or_else(|| invalid("no rollback projection"))?;
            return restore_selection(app, window, *previous, failed, projection);
        }
        if let Request::Verify { revision, view, .. } = &request {
            return verify_authority(app, window, published.as_deref(), *revision, *view);
        }
        if let Request::Select { intent, .. } = request {
            let previous = published
                .as_ref()
                .ok_or_else(|| invalid("no published Dock projection"))?;
            if mount.pending.is_some()
                || app.workspace.dock().tree(window) != Some(&previous.layout)
            {
                return Err(invalid("stale Dock selection"));
            }
            if state.next_revision == u64::MAX {
                return Err(invalid("Dock scope exhausted"));
            }
            let projection = state
                .controller
                .projection(window)
                .filter(|p| p.spec() == previous.spec())
                .ok_or_else(|| invalid("Dock host does not match the active projection"))?;
            let selected = app
                .workspace
                .select_dock_projection(projection, &intent)
                .map_err(|e| ErrorBody::new(codes::INVALID_PARAMS, e.to_string()))?
                .ok_or_else(|| invalid("unrelated Dock selection"))?;
            tracing::info!(%window, view_id = %format!("view-{}", selected.get()), "native Dock selection committed");
            if selected != previous.active {
                app.ui.controls.cancel_hidden_view_gestures(
                    app.workspace.session_mut(),
                    &format!("view-{}", previous.active.get()),
                );
                app.ui_pump();
            }
        }
        state.staged = None;
        let next = state
            .refresh(app, window, main_tab, published.as_ref())
            .map_err(|e| ErrorBody::new(codes::INVALID_PARAMS, e))?;
        state.staged = Some(next);
        Ok(json!({"projected":true}))
    }

    pub(crate) fn submit_staged(
        &self,
        window: WindowId,
        receipt: Option<String>,
    ) -> Result<(), String> {
        let mut state = self.0.borrow_mut();
        let next = state.staged.take().ok_or("no finite Dock projection")?;
        if next.window != window {
            return Err("foreign Dock projection".into());
        }
        let mount = state.mounts.get_mut(&window).ok_or("no Dock host")?;
        if mount.pending.is_some() {
            return Err("Dock renderer update pending".into());
        }
        if receipt.is_none()
            && mount
                .published
                .as_ref()
                .is_some_and(|old| old.spec() == next.spec())
        {
            return Ok(());
        }
        let pin = mount.pin;
        let driver = mount.driver.clone();
        let published = mount.published.clone();
        mount.pending = Some(next.clone());
        drop(state);
        let weak = Rc::downgrade(&self.0);
        let mut sender = driver.clone();
        driver.queue_view_update(pin, next.spec().clone(), move |result| {
            let Some(port) = weak.upgrade() else { return };
            let mut state = port.borrow_mut();
            let Some(mount) = state.mounts.get_mut(&window) else {
                return;
            };
            if mount.pin != pin || !mount.pending.as_ref().is_some_and(|p| Rc::ptr_eq(p, &next)) {
                return;
            }
            mount.pending = None;
            if result.is_ok() {
                mount.published = Some(next.clone());
                mount.retry = false;
                // Deliver current per-view projections to the new scoped
                // bindings only after the actual driver acknowledged it.
                next.replay(&state.projections, &mut sender, published.is_none());
            } else {
                // Do not publish stale routes. The next event re-reads
                // the authoritative model and tries a fresh projection.
                mount.published = published;
                if let Some(id) = receipt.as_ref()
                    && let Some(old) = mount.published.as_ref()
                {
                    mount.rollback = Some(Rollback {
                        previous: old.active,
                        failed: next.clone(),
                        receipt: id.clone(),
                    });
                    mount.dirty = true;
                    return; // model rollback must precede the rejected receipt
                }
                if !mount.retry {
                    mount.retry = true;
                    mount.dirty = true;
                }
            }
            if let Some(id) = receipt {
                let event = if result.is_ok() {
                    Event::result_ok(id, json!({}))
                } else {
                    Event::result_err(
                        id,
                        ErrorBody::new(codes::UNAVAILABLE, "Dock projection update rejected"),
                    )
                };
                sender.post_event(window, &event);
            }
        });
        Ok(())
    }

    pub(crate) fn replay_projections(&self, driver: &mut dyn WindowDriver) {
        let state = self.0.borrow();
        for mount in state.mounts.values() {
            if let Some(current) = &mount.published {
                current.replay(&state.projections, driver, false);
            }
        }
    }

    pub(crate) fn route(&self, window: WindowId, params: &mut Value) -> Result<Routed, String> {
        let state = self.0.borrow();
        let mount = state.mounts.get(&window).ok_or("no native Dock host")?;
        let current = mount
            .published
            .as_ref()
            .ok_or("Dock projection not acknowledged")?;
        if state.transfer.is_some()
            || mount.rollback.is_some()
            || mount
                .pending
                .as_ref()
                .is_some_and(|next| next.revision != current.revision)
        {
            return Err("Dock scope transition pending".into());
        }
        let command_id = params["command_id"]
            .as_str()
            .ok_or("missing command id")?
            .to_owned();
        let expect_receipt = params["expect_receipt"]
            .as_bool()
            .ok_or("missing receipt policy")?;
        if params.as_object().is_none_or(|p| p.len() != 3) {
            return Err("malformed command envelope".into());
        }
        let body = params["intent"].as_object_mut().ok_or("missing intent")?;
        let origin = format!("view-{}", mount.pin.view.get());
        let binding = body
            .get("control_id")
            .and_then(Value::as_str)
            .ok_or("missing scoped control")?
            .to_owned();
        let target = body
            .get("target")
            .and_then(Value::as_str)
            .ok_or("missing logical target")?
            .to_owned();
        let prefix = format!("{origin}:a{}:m1:{binding}:", mount.pin.attach_epoch);
        if body.get("origin_view").and_then(Value::as_str) != Some(origin.as_str())
            || command_id
                .strip_prefix(&prefix)
                .and_then(|n| n.parse::<u64>().ok())
                .is_none_or(|n| n == 0)
        {
            return Err("foreign or stale mounted Dock origin".into());
        }
        if let ComponentSpec::DockTabs { tabs, .. } = &current.spec().root
            && tabs
                .selection
                .as_ref()
                .is_some_and(|selection| selection.target == target)
            && tabs.key.0 == binding
        {
            let intent = decode_selection(body, expect_receipt)?;
            return Ok(Routed::Selection(intent));
        }
        let mapped = current
            .resolve(&binding, &target)
            .ok_or("inactive or stale Dock control")?;
        let kind = body.get("kind").and_then(Value::as_str);
        let allowed = match &mapped.allowed {
            Allowed::Gesture => matches!(kind, Some("begin" | "preview" | "commit" | "cancel")),
            Allowed::Action { action, parameters } => {
                let matches_parameters = match parameters {
                    Parameters::Dynamic => true,
                    Parameters::Exact(expected) => {
                        body.get("params").filter(|p| !p.is_null()) == expected.as_ref()
                    }
                };
                kind == Some("action")
                    && body.get("action").and_then(Value::as_str) == Some(action.as_str())
                    && matches_parameters
            }
        };
        if !allowed {
            return Err("Dock control action does not match its rendered binding".into());
        }
        let view = mapped.view;
        body.insert("control_id".into(), Value::from(mapped.original.clone()));
        body.insert(
            "origin_view".into(),
            Value::from(format!("view-{}", view.get())),
        );
        Ok(Routed::Product {
            revision: current.revision,
            view,
        })
    }

    pub(crate) fn remember_main_tab(&self, window: WindowId, index: usize) {
        if let Some(mount) = self.0.borrow_mut().mounts.get_mut(&window) {
            mount.main_tab = index;
        }
    }

    pub(crate) fn translate_projection(
        &self,
        window: WindowId,
        view: &str,
        event: &Event,
    ) -> Option<Event> {
        let view = view
            .strip_prefix("view-")?
            .parse::<u64>()
            .ok()
            .and_then(ViewInstanceId::new)?;
        let Event::Notify { data, .. } = event else {
            return Some(event.clone());
        };
        let target = data["target"].as_str()?;
        let mut state = self.0.borrow_mut();
        let tracked = if view == main_view_instance() {
            crate::screens::main_view_targets()
                .iter()
                .any(|t| t == target)
        } else if view == secondary_view_instance() {
            crate::screens::secondary_view_targets()
                .iter()
                .any(|t| t == target)
        } else {
            false
        };
        if tracked {
            state
                .projections
                .insert((view, target.into()), event.clone());
        }
        let Some(mount) = state.mounts.get(&window) else {
            return Some(event.clone());
        };
        let Some(current) = mount.published.as_ref() else {
            return mount.pending.is_none().then(|| event.clone());
        };
        if current.active != view {
            return None;
        }
        let binding = current.binding_for_target(view, target)?;
        let mut result = event.clone();
        if let Event::Notify { data, .. } = &mut result {
            data["control_id"] = Value::from(binding);
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_ui::{BackendReport, behavior::CommandIntent};

    #[test]
    fn finite_bodies_use_single_workspace_and_stable_distinct_controls() {
        let mut app = SynvelisApp::new(BackendReport::available("test", "dock".into()));
        let window = WindowId::new(1).unwrap();
        app.op_window_adopt(&json!({"window_id":"w1"})).unwrap();
        for view in ["view-1", "view-2"] {
            app.op_view_attach(&json!({"window_id":"w1","view_id":view}))
                .unwrap();
        }
        let mut state = State::default();
        let current = state.refresh(&mut app, window, 1, None).unwrap();
        let active = app.workspace.active_view_in(window).unwrap();
        assert_eq!(current.active, active);
        let target = synvelis_workspace::controls_ui::TRANSPORT_POSITION_TARGET;
        let main = current
            .binding_for_target(main_view_instance(), target)
            .unwrap();
        let secondary = current
            .binding_for_target(secondary_view_instance(), target)
            .unwrap();
        assert_ne!(main, secondary);
        assert_eq!(
            current.resolve(main, target).is_some(),
            active == main_view_instance()
        );
        assert_eq!(
            current.resolve(secondary, target).is_some(),
            active == secondary_view_instance()
        );
        let ComponentSpec::DockTabs { tabs, .. } = &current.spec().root else {
            panic!("two tab root")
        };
        let other = 1 - tabs.active;
        let intent = CommandIntent::Action {
            target: tabs.selection.as_ref().unwrap().target.clone(),
            control_id: tabs.key.0.clone(),
            sequence: 1,
            action: TAB_SELECT_ACTION.into(),
            params: Some(json!({"index":other})),
            source: None,
            origin_view: Some("view-1".into()),
        };
        let picked = app
            .workspace
            .select_dock_projection(state.controller.projection(window).unwrap(), &intent)
            .unwrap()
            .unwrap();
        assert_ne!(picked, active);
        assert_eq!(app.workspace.active_view_in(window), Some(picked));
        assert_eq!(app.workspace.dock().owner_of(active), Some(window));
        let next = state.refresh(&mut app, window, 1, Some(&current)).unwrap();
        assert_eq!(next.active, picked);
        assert!(next.resolve(main, target).is_none());
        assert!(next.resolve(secondary, target).is_none());
    }
}
