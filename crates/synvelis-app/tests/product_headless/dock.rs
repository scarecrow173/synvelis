//! One production event loop and one `WorkspaceManager` throughout the drag.
//! GPUI simulation supplies measured clients, never a synthetic drop token.
use super::*;
use ruviform_ui::{
    DockDestination, DockMountReceipt, DockTarget, DriverEvent, DropZone, WindowDriver,
};
use ruviform_ui_gpui::{DockPublishedPair, DockPublishedSource, ViewMountPin};
use synvelis_app::{main_view_instance, secondary_view_instance};
use synvelis_project::{MusicalRange, MusicalTick};
use synvelis_workspace::{TimeSelection, ViewState, ViewType};

#[path = "../common/dock_pointer.rs"]
mod pointer;
use pointer::{FLOAT_X, FLOAT_Y, desktop, frame, main_zone, press_deck};

struct Observed {
    project: synvelis_project::Project,
    revision: u64,
    state: ViewState,
    owner: WindowId,
    generation: u64,
    pending: Option<DockMountReceipt>,
    published: Option<DockPublishedPair>,
}

impl Mounted {
    fn docked() -> Self {
        let mut app = SynvelisApp::new(BackendReport::available(
            "gpui",
            ruviform_ui_gpui::version().to_owned(),
        ));
        let view = secondary_view_instance();
        let range = MusicalRange::try_new(MusicalTick::new(240), MusicalTick::new(960)).unwrap();
        app.workspace_mut()
            .adopt_view(view, ViewType::Mixer, "Secondary", None)
            .unwrap();
        app.workspace_mut()
            .set_time_selection(view, Some(TimeSelection::Musical(range)))
            .unwrap();
        let appearance = LiveAppearance::new(None, None).expect("bundled theme");
        Self::compose_views(GpuiObserver::new(), app, None, Some(appearance), true)
    }

    fn inspect(&self) -> Observed {
        let adapter = self.adapter.borrow();
        let shell = adapter.shell();
        shell.inspect_dock(|app, pending, published| {
            let deck = secondary_view_instance();
            let ws = app.workspace();
            let layout = ws.dock();
            assert_eq!(layout.owner_of(main_view_instance()), Some(self.main));
            assert_eq!(shell.view_window(&main_view_id()), Some(self.main));
            let owner = layout.owner_of(deck).unwrap();
            assert_eq!(shell.view_window(&secondary_view_id()), Some(owner));
            assert_eq!(ws.active_view_in(owner), Some(deck));
            assert_eq!(layout.is_transferring(deck), pending.is_some());
            let views = app.op_view_list();
            let rows = views["views"].as_array().unwrap();
            assert_eq!(rows.len(), 2);
            let view = rows
                .iter()
                .find(|row| row["view_id"] == secondary_view_id())
                .unwrap();
            assert_eq!(view["window_id"], owner.to_string());
            assert_eq!(view["attached"], true);
            Observed {
                project: ws.session().controller().live().clone(),
                revision: ws.session().controller().live_revision().0,
                state: ws.state(deck).unwrap().clone(),
                owner,
                generation: view["generation"].as_u64().unwrap(),
                pending,
                published,
            }
        })
    }

    fn tick(&mut self) {
        self.adapter
            .borrow_mut()
            .on_event(DriverEvent::Tick, self.ui.driver_mut());
    }

    fn pump(&mut self) {
        for _ in 0..4 {
            self.tick();
            self.settle();
        }
    }

    fn header_drag(&mut self, x: f64, y: f64) -> DockDestination {
        press_deck(&mut self.ui, self.deck);
        self.settle();
        let pressed = frame(&mut self.ui, self.deck);
        assert!(pressed.captured);
        self.ui
            .simulate(&pressed, SimulatedInput::CapturedMove { x, y })
            .unwrap();
        self.settle();
        let preview = self.ui.driver().dock_preview().expect("RF target");
        let moved = frame(&mut self.ui, self.deck);
        self.ui
            .simulate(&moved, SimulatedInput::CapturedUp { x, y })
            .unwrap();
        self.settle();
        self.tick();
        preview
    }

    fn assert_host(&self, pin: ViewMountPin) {
        let host = self.target(pin.window);
        assert_eq!(
            pin,
            ViewMountPin::new(pin.window, host.view, host.attach_epoch, host.generation)
        );
    }

    fn drawn_key(&self, window: WindowId, suffix: &str) -> Option<ComponentKey> {
        self.ui
            .drawn(window)?
            .components
            .iter()
            .find(|c| c.key.0.ends_with(suffix))
            .map(|c| c.key.clone())
    }

    fn main_seek(&self) -> Option<serde_json::Value> {
        self.ui
            .observe(self.main)
            .unwrap()
            .components
            .into_iter()
            .find(|c| c.key.0 == "seek.position")
            .expect("mounted main seek")
            .snapshot
            .observed
            .map(|value| value.value)
    }

    fn transport(&mut self) {
        for (key, action, status) in [
            (DECK_PLAY, "play", "Playing"),
            (DECK_STOP, "stop", "Stopped"),
        ] {
            let button = self.drawn_key(self.deck, key).unwrap();
            self.click(&button.0, action);
            assert_eq!(
                self.screen.borrow().transport.status.as_deref(),
                Some(status)
            );
        }
        self.seek();
    }

    fn seek(&mut self) {
        let shown = frame(&mut self.ui, self.deck);
        let (key, bounds) = shown
            .clipped
            .iter()
            .find(|(k, _)| k.0.ends_with(":seek2.position"))
            .unwrap_or_else(|| panic!("missing Seek in {:?}", shown.clipped));
        let start = self.ui.intents().len();
        let x = bounds.x + bounds.width * if self.deck == self.main { 0.25 } else { 0.65 };
        let y = bounds.y + bounds.height / 2.;
        for input in [
            SimulatedInput::MouseDown {
                x: bounds.x + bounds.width * 0.1,
                y,
            },
            SimulatedInput::MouseMove { x, y, held: true },
            SimulatedInput::MouseUp { x, y },
        ] {
            let current = frame(&mut self.ui, self.deck);
            self.ui.simulate(&current, input).unwrap();
            self.settle();
        }
        let intents = self.ui.intents();
        let commands = &intents[start..];
        for kind in ["begin", "commit"] {
            let matching = commands
                .iter()
                .filter(|i| i.params["intent"]["kind"] == kind)
                .collect::<Vec<_>>();
            assert_eq!(matching.len(), 1, "{commands:?}");
            assert_eq!(matching[0].params["intent"]["target"], "transport/position");
        }
        let actual = self.screen.borrow().transport.position_seconds.unwrap();
        assert!(actual > 0., "{commands:?}");
        let deck = self.ui.observe(self.deck).unwrap();
        let snapshot = &deck
            .components
            .iter()
            .find(|c| &c.key == key)
            .unwrap()
            .snapshot;
        assert_eq!(
            snapshot.observed.as_ref().unwrap().value,
            actual,
            "{commands:?}"
        );
    }
}

fn assert_committed(
    before: &Observed,
    token: DockMountReceipt,
    after: &Observed,
) -> DockPublishedPair {
    let pair = after.published.expect("RF completion");
    assert_eq!(pair.operation, token.operation());
    assert_eq!(pair.report.view, secondary_view_instance());
    assert_eq!(pair.report.from, Some(before.owner));
    assert_eq!(pair.report.to, after.owner);
    assert_ne!(after.owner, before.owner);
    assert_eq!(after.generation, before.generation + 1);
    assert_eq!(after.state, before.state);
    assert_eq!(after.project, before.project);
    assert_eq!(after.revision, before.revision);
    assert!(after.pending.is_none());
    pair
}

#[test]
fn appearance_keeps_the_chosen_density_and_targets_the_new_hosts() {
    fn density(m: &mut Mounted, choice: &str) {
        let key = m
            .drawn_key(m.deck, &format!(":appearance.{choice}"))
            .unwrap();
        m.click(&key.0, choice);
    }

    fn height(m: &mut Mounted) -> f64 {
        let key = m.drawn_key(m.deck, DECK_PLAY).unwrap();
        frame(&mut m.ui, m.deck).clipped[&key].height
    }

    fn relocate(m: &mut Mounted, suffix: &str) {
        let key = m.drawn_key(m.deck, suffix).unwrap();
        m.ui.try_invoke(m.deck, &key).unwrap();
        m.deck = m.main;
        m.settle();
        m.pump();
        m.deck = m.inspect().owner;
    }

    let mut m = Mounted::docked();
    m.pump();
    density(&mut m, "compact");
    let compact = height(&mut m);
    relocate(&mut m, ":screen2.dock.detach");
    assert_ne!(m.deck, m.main);
    assert_eq!(height(&mut m), compact);
    density(&mut m, "comfortable");
    let comfortable = height(&mut m);
    assert!(comfortable > compact);
    relocate(&mut m, ":screen2.dock.redock");
    assert_eq!(m.deck, m.main);
    assert_eq!(height(&mut m), comfortable);
    density(&mut m, "compact");
    assert_eq!(height(&mut m), compact);
}

#[test]
fn product_tab_pointer_moves_preserve_selection_project_and_route_each_command_once() {
    let mut m = Mounted::docked();
    m.pump();
    let size = frame(&mut m.ui, m.main).viewport;
    desktop(&mut m.ui, m.main, size, 0);
    m.pump();
    let start = m.inspect();
    assert!(start.state.time_selection.is_some());
    assert_eq!(start.owner, m.main);
    assert!(start.published.is_none());
    let main_host = m.target(m.main);
    assert!(matches!(
        m.header_drag(f64::from(FLOAT_X), f64::from(FLOAT_Y)),
        DockDestination::Detach(_)
    ));
    let reserved = m.inspect();
    assert_eq!(reserved.owner, m.main);
    assert_eq!(reserved.generation, start.generation);
    let detach = reserved.pending.unwrap();
    desktop(&mut m.ui, m.main, size, 0);
    m.pump();
    let floating = m.inspect();
    let pair = assert_committed(&start, detach, &floating);
    let DockPublishedSource::Occupied(main) = pair.source else {
        panic!("main must stay mounted")
    };
    m.assert_host(main);
    m.assert_host(pair.target);
    assert_ne!(main_host.attach_epoch, main.attach_epoch);
    m.deck = floating.owner;
    assert_eq!(m.ui.driver().windows().len(), 2);
    assert_eq!(
        frame(&mut m.ui, m.main).leaves[0].views(),
        &[main_view_instance()]
    );
    assert_eq!(
        frame(&mut m.ui, m.deck).leaves[0].views(),
        &[secondary_view_instance()]
    );
    assert!(m.drawn_key(m.main, ":project.save").is_some());
    assert!(m.drawn_key(m.main, DECK_PLAY).is_none());
    assert!(m.drawn_key(m.deck, ":screen2.dock.redock").is_some());
    m.transport();

    let (x, y) = main_zone(&mut m.ui, m.main);
    assert_eq!(
        m.header_drag(x, y),
        DockDestination::Redock(DockTarget::Zone {
            window: m.main,
            anchor: main_view_instance(),
            zone: DropZone::Tab,
        })
    );
    let redock = m.inspect().pending.unwrap();
    assert_ne!(detach.operation(), redock.operation());
    m.deck = m.main;
    m.pump();
    let joined = m.inspect();
    let pair = assert_committed(&floating, redock, &joined);
    assert!(matches!(pair.source, DockPublishedSource::Empty(_)));
    m.assert_host(pair.target);
    assert_ne!(main.attach_epoch, pair.target.attach_epoch);
    assert_eq!(m.ui.driver().windows(), [m.main]);
    assert_eq!(
        frame(&mut m.ui, m.main).leaves[0].views(),
        &[main_view_instance(), secondary_view_instance()]
    );
    assert!(m.drawn_key(m.main, ":screen2.dock.detach").is_some());
    let inactive = m.main_seek();
    m.transport();
    assert_eq!(m.main_seek(), inactive);
    let seconds = m.screen.borrow().transport.position_seconds.unwrap();
    assert_ne!(inactive, Some(serde_json::json!(seconds)));
    let header = frame(&mut m.ui, m.main).leaves[0].headers()[0];
    let x = header.x + header.width / 2.;
    let y = header.y + header.height / 2.;
    let before = m.ui.intents().len();
    for input in [
        SimulatedInput::MouseDown { x, y },
        SimulatedInput::MouseUp { x, y },
    ] {
        let current = frame(&mut m.ui, m.main);
        m.ui.simulate(&current, input).unwrap();
        m.settle();
    }
    assert_eq!(m.ui.intents().len(), before + 1);
    assert!(m.drawn_key(m.main, DECK_PLAY).is_none());
    assert!(m.drawn_key(m.main, ":project.save").is_some());
    assert_eq!(m.main_seek(), Some(serde_json::json!(seconds)));
}
