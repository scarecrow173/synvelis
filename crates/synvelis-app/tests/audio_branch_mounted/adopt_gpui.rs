//! Actual GPUI mounted Preview/Cancel/Confirm; no OS/device claim.
use super::super::fixture::{assert_adoption_pcm, consequence};
use super::*;

#[test]
fn gpui_audio_adoption_draws_exact_preview_and_requires_separate_confirm() {
    let f = fixture("adgpui");
    let before = inventory(&f.bundle);
    let generation = f.engine.control_generation();
    let mut mounted = Mounted::new(f.app);
    mounted.select(0);
    mounted.invoke(&format!(
        "audio-branches.pin.{}",
        f.candidate.branch.to_tagged()
    ));
    mounted.invoke("audio-branches.compare");
    assert!(!has_drawn(&mounted, "audio-branches.confirm"));
    mounted.invoke("audio-branches.preview");
    let drawn = mounted.gui.observer().drawn(mounted.window).unwrap();
    let plan = &drawn
        .components
        .iter()
        .find(|component| component.key.0 == "audio-branches.adopt-consequence")
        .expect("actual GPUI preview consequence table")
        .plan;
    let DrawnPlan::Table { rows, .. } = plan else {
        panic!("preview consequence is a real table");
    };
    let [row] = rows.as_slice() else {
        panic!("one exact configured mute change");
    };
    assert_eq!(row[0].as_deref(), Some("muted"));
    assert_eq!(row[1].as_deref(), Some("false"));
    assert_eq!(row[2].as_deref(), Some("true"));
    assert!(
        consequence(&mounted.screen.borrow())
            .unwrap()
            .selection
            .is_none()
    );
    assert!(has_drawn(&mounted, "audio-branches.confirm"));
    assert!(has_drawn(&mounted, "audio-branches.cancel"));
    assert_pcm(&f.engine);
    assert_eq!(f.engine.control_generation(), generation);
    assert_eq!(inventory(&f.bundle), before);
    mounted.invoke("audio-branches.cancel");
    assert!(!has_drawn(&mounted, "audio-branches.confirm"));
    assert_eq!(
        mounted.drawn_label("audio-branches.variant-diff.semantic.completeness"),
        "completeness: partial"
    );
    assert!(
        mounted
            .drawn_label("audio-branches.variant-diff.signal.state")
            .contains("unavailable")
    );
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), before);
    mounted.invoke("audio-branches.preview");
    mounted.invoke("audio-branches.confirm");
    assert!(!has_drawn(&mounted, "audio-branches.confirm"));
    assert!(!has_drawn(&mounted, "audio-branches.result"));
    assert!(
        mounted
            .drawn_label("audio-branches.adopted")
            .contains(&f.candidate.branch.to_tagged())
    );
    assert_eq!(
        f.engine.source_map().unwrap().project_revision.0,
        f.initial_revision.0 + 1
    );
    assert_adoption_pcm(&f.engine, true, true);
    let after = inventory(&f.bundle);
    for (path, bytes) in &before {
        assert_eq!(&after[path], bytes);
    }
}
