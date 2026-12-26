//! Actual GPUI `TestAppContext` + the same mounted `Product`/`NativeShell`.

use std::cell::RefCell;
use std::rc::Rc;

use ruviform_ui::WindowSpec;
use ruviform_ui_gpui::{GpuiGuiTest, ViewMount};
use synvelis_workspace::VcsViewMode;

use super::history_key;
use super::product::{Fixture, Product, prepare};

fn settle(gui: &mut GpuiGuiTest, product: &Rc<RefCell<Product>>) {
    for _ in 0..3 {
        let owner = Rc::clone(product);
        gui.observer_mut()
            .settle(move |event, driver| owner.borrow_mut().event(event, driver));
    }
}

fn invoke(gui: &mut GpuiGuiTest, product: &Rc<RefCell<Product>>, key: &str) {
    gui.observer()
        .try_invoke(product.borrow().window, &key.into())
        .unwrap();
    settle(gui, product);
}

fn row(gui: &mut GpuiGuiTest, product: &Rc<RefCell<Product>>, oid: &str) {
    let (window, index, key) = {
        let mounted = product.borrow();
        let (view, spec) = mounted.observation();
        let index = view.rows.iter().position(|r| r.commit_oid == oid).unwrap();
        (mounted.window, index, history_key(&spec))
    };
    gui.observer().try_select_row(window, &key, index).unwrap();
    settle(gui, product);
    let actual = product.borrow().observation().0;
    assert_eq!(actual.selected.as_deref(), Some(oid));
}

#[test]
fn gpui_vcs_history_fixed_merge_parent_and_repin_are_read_only() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let revision = app.workspace().session().revision();
    let (view, inst, screens, host, state) = prepare(&mut app);
    let mut gui = GpuiGuiTest::new();
    let window = gui
        .observer_mut()
        .driver_mut()
        .create_view_window(&WindowSpec::default(), ViewMount { host, theme: None })
        .unwrap();
    let product = Rc::new(RefCell::new(Product::new(
        app, view, inst, screens, window, state,
    )));
    settle(&mut gui, &product);
    assert!(product.borrow().attached);
    invoke(&mut gui, &product, "vcs.refresh");
    let observed = product.borrow().observation().0;
    assert_eq!(observed.rows.len(), 4);
    let merge = observed
        .rows
        .iter()
        .find(|r| r.commit_oid == fixture.merge)
        .unwrap();
    assert_eq!(merge.parents, [fixture.left.clone(), fixture.right.clone()]);
    row(&mut gui, &product, &fixture.merge);
    assert!(product.borrow().observation().0.selection.is_none());
    invoke(&mut gui, &product, "vcs.pin.b");
    assert!(product.borrow().observation().0.selection.is_none());
    invoke(&mut gui, &product, &format!("vcs.parent.{}", fixture.right));
    let (paired, spec) = product.borrow().observation();
    let key = fixture.assert_compare(&paired, &fixture.right, VcsViewMode::SideBySide);
    assert_eq!(
        paired.selection.as_ref().unwrap().chosen_parent.as_deref(),
        Some(&fixture.right[..12])
    );
    let shown = serde_json::to_string(&spec).unwrap();
    assert!(
        shown.contains(&fixture.right) && shown.contains(&fixture.merge) && shown.contains(&key)
    );
    invoke(&mut gui, &product, "vcs.compare");
    assert_eq!(
        fixture.assert_compare(
            &product.borrow().observation().0,
            &fixture.right,
            VcsViewMode::SideBySide
        ),
        key
    );
    invoke(&mut gui, &product, "vcs.mode.focus");
    assert_eq!(
        fixture.assert_compare(
            &product.borrow().observation().0,
            &fixture.right,
            VcsViewMode::ChangeFocus
        ),
        key
    );
    row(&mut gui, &product, &fixture.base);
    // Selecting another row alone changes neither pin nor ChangeSet.
    assert_eq!(
        fixture.assert_compare(
            &product.borrow().observation().0,
            &fixture.right,
            VcsViewMode::ChangeFocus
        ),
        key
    );
    invoke(&mut gui, &product, "vcs.pin.a");
    let next = product.borrow().observation().0;
    let next_key = fixture.assert_compare(&next, &fixture.base, VcsViewMode::ChangeFocus);
    assert_ne!(key, next_key, "a new pair must not keep the old diff");
    assert_eq!(next.selection.as_ref().unwrap().chosen_parent, None);
    assert_eq!(next.project_revision, revision);
    invoke(&mut gui, &product, "vcs.mode.side");
    assert_eq!(
        fixture.assert_compare(
            &product.borrow().observation().0,
            &fixture.base,
            VcsViewMode::SideBySide
        ),
        next_key
    );
    invoke(&mut gui, &product, "vcs.clear");
    assert!(product.borrow().observation().0.selection.is_none());
    fixture.assert_disk();
}
