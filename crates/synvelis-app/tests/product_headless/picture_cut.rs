//! Positive GPUI pointer/paint-to-Project proof for the existing Arrangement
//! review. Test the typed boundary and a native decode of real I420 Matroska.
//! No raw intent or `ViewHost` selector performs adoption on behalf of the user.

use super::{ComponentKey, DrawnPlan, GpuiObserver, Mounted, SimulatedInput, picture_cut_review};

const TABLE: &str = "picture.cut_candidates";
const ADOPT: &str = "picture.cut_candidates.adopt";

impl Mounted {
    fn cut_table(&self) -> DrawnPlan {
        self.ui
            .drawn(self.main)
            .expect("mounted Arrangement")
            .components
            .into_iter()
            .find(|component| component.key.0 == TABLE)
            .expect("rendered picture cut table")
            .plan
    }

    fn click_cut_table_band(&mut self, band: usize, bands: usize) {
        let frame = self.ui.inspect_frame(&self.target(self.main)).unwrap();
        let rect = frame.clipped[&ComponentKey::from(TABLE)];
        // A tiny, unscrolled table: header then equal-height data rows.
        // Derive client coordinates from the actual paint, then require the
        // toolkit's emitted row index to agree with the chosen band.
        let band = f64::from(u32::try_from(band).unwrap());
        let bands = f64::from(u32::try_from(bands).unwrap());
        let x = rect.x + rect.width * 0.5;
        let y = rect.y + rect.height * ((band + 0.5) / bands);
        self.ui
            .simulate(&frame, SimulatedInput::MouseDown { x, y })
            .unwrap();
        self.settle();
        let frame = self.ui.inspect_frame(&self.target(self.main)).unwrap();
        self.ui
            .simulate(&frame, SimulatedInput::MouseUp { x, y })
            .unwrap();
        self.settle();
    }

    fn click_arrangement_key(&mut self, key: &str) {
        let frame = self.ui.inspect_frame(&self.target(self.main)).unwrap();
        self.ui
            .simulate(&frame, SimulatedInput::Click(ComponentKey::from(key)))
            .unwrap();
        self.settle();
    }

    fn has_arrangement_key(&self, key: &str) -> bool {
        self.ui
            .observe(self.main)
            .unwrap()
            .components
            .iter()
            .any(|component| component.key.0 == key)
    }
}

#[test]
fn gpui_picture_cut_paints_exact_pts_and_only_pointer_adoption_creates_a_cue() {
    let (app, commits) = picture_cut_review::fixture("gpui", 2);
    let mut mounted = Mounted::compose_app(GpuiObserver::new(), app, None, None);
    let DrawnPlan::Table { header, rows } = mounted.cut_table() else {
        panic!("expected the GPUI table drawing plan");
    };
    assert_eq!(header[1..3], ["Previous PTS", "Current PTS"]);
    assert_eq!(rows.len(), 2);
    for (row, previous, current, sample) in [
        (&rows[0], "5 @ 1/25 s", "6 @ 1/25 s", "2320 @ 48000 Hz"),
        (&rows[1], "6 @ 1/25 s", "7 @ 1/25 s", "4240 @ 48000 Hz"),
    ] {
        assert_eq!(row[0].as_deref(), Some(sample));
        assert_eq!(row[1].as_deref(), Some(previous));
        assert_eq!(row[2].as_deref(), Some(current));
        assert_eq!(row[4].as_deref(), Some("840"));
        assert_eq!(row[5].as_deref(), Some("840"));
        assert_eq!(row[6].as_deref(), Some("840/1020"));
    }

    assert!(!mounted.has_arrangement_key(ADOPT));
    let before = mounted.ui.intents().len();
    mounted.click_cut_table_band(0, 3);
    assert_eq!(mounted.ui.intents().len(), before, "header is not a row");
    assert!(!mounted.has_arrangement_key(ADOPT));
    mounted.click_cut_table_band(2, 3);
    let after = mounted.ui.intents();
    assert_eq!(after.len(), before + 1, "one toolkit intent");
    assert_eq!(after[before].params["intent"]["control_id"], TABLE);
    assert_eq!(after[before].params["intent"]["params"]["row"], 1);
    assert!(mounted.has_arrangement_key(ADOPT));
    assert!(commits.borrow().is_empty(), "selection is read-only");

    mounted.click_arrangement_key(ADOPT);
    assert_eq!(commits.borrow().len(), 1);
    assert_eq!(commits.borrow()[0].1, [4240]);
    assert!(!mounted.has_arrangement_key(TABLE));
    mounted.click_arrangement_key("project.undo");
    assert_eq!(commits.borrow().len(), 2);
    assert_eq!(commits.borrow()[1].1, [] as [i64; 0]);
    mounted.click_arrangement_key("project.redo");
    assert_eq!(commits.borrow().len(), 3);
    assert_eq!(commits.borrow()[2].1, [4240]);
}

#[test]
fn gpui_starts_native_cut_scan_and_adopts_the_drawn_second_frame_on_click() {
    use ruviform_ui::DriverEvent;
    use ruviform_ui_test::TestApp;
    use std::time::{Duration, Instant};

    let dir = super::PreferenceFixture::new("native-cut-gpui");
    let (app, commits) = picture_cut_review::native_bundle("gpui", &dir.dir);
    let mut mounted = Mounted::compose_app(GpuiObserver::new(), app, None, None);
    assert!(!mounted.has_arrangement_key(TABLE));
    mounted.click_arrangement_key("picture.cut_candidates.analyze");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !mounted.has_arrangement_key(TABLE) {
        assert!(Instant::now() < deadline, "native scan was not mounted");
        mounted
            .adapter
            .borrow_mut()
            .on_event(DriverEvent::Tick, mounted.ui.driver_mut());
        mounted.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    let DrawnPlan::Table { rows, .. } = mounted.cut_table() else {
        panic!("expected GPUI table drawing plan");
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][1].as_deref(), Some("200000000 @ 1/1000000000 s"));
    assert_eq!(rows[0][2].as_deref(), Some("240000000 @ 1/1000000000 s"));
    assert_eq!(rows[0][6].as_deref(), Some("840/1020"));
    assert!(commits.borrow().is_empty());
    mounted.click_cut_table_band(1, 2);
    assert!(mounted.has_arrangement_key(ADOPT));
    assert!(commits.borrow().is_empty());
    mounted.click_arrangement_key(ADOPT);
    assert_eq!(commits.borrow()[0].1, [2320]);
    mounted.click_arrangement_key("project.undo");
    assert_eq!(commits.borrow().len(), 2);
    assert_eq!(commits.borrow()[1].1, [] as [i64; 0]);
}
