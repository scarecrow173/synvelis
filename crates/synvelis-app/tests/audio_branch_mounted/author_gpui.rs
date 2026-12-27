//! Mounted GPUI authoring and explicit adoption.
use super::super::fixture::{assert_authoring_inventory, assert_foreign_muted_pcm};
use super::*;
use synvelis_workspace::EnginePort;

#[test]
fn gpui_audio_create_and_mute_candidate_then_repin_compare_preview_confirm() {
    let f = fixture("author-gpui");
    let before = inventory(&f.bundle);
    let builds = f.engine.graph_builds();
    let generation = f.engine.control_generation();
    let mut m = Mounted::new(f.app);
    m.select(1);
    assert!(has_drawn(&m, "audio-branches.create"));
    m.invoke("audio-branches.create");
    assert!(!has_drawn(&m, "audio-branches.compare"));
    let choices: Vec<_> = m
        .gui
        .observer()
        .drawn(m.window)
        .unwrap()
        .components
        .into_iter()
        .filter(|c| c.key.0.starts_with("audio-branches.pin."))
        .map(|c| c.key.0)
        .collect();
    let [candidate] = choices.as_slice() else {
        panic!("exactly one created candidate")
    };
    m.invoke(candidate);
    assert!(m.drawn_label("audio-branches.pinned").ends_with("rev 1"));
    m.invoke("audio-branches.edit-muted");
    assert!(!has_drawn(&m, "audio-branches.pinned"));
    assert!(!has_drawn(&m, "audio-branches.compare"));
    assert_eq!(f.engine.graph_builds(), builds);
    assert_eq!(f.engine.control_generation(), generation);
    assert_pcm(&f.engine);
    let metadata = assert_authoring_inventory(&f.bundle, &before);
    m.invoke(candidate);
    assert!(m.drawn_label("audio-branches.pinned").ends_with("rev 2"));
    m.invoke("audio-branches.compare");
    assert!(
        m.drawn_label("audio-branches.result")
            .contains("Signal not measured")
    );
    assert!(
        m.drawn_label("audio-branches.variant-diff.signal.state")
            .contains("unavailable")
    );
    m.invoke("audio-branches.preview");
    assert!(has_drawn(&m, "audio-branches.confirm"));
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), metadata);
    m.invoke("audio-branches.confirm");
    assert!(!has_drawn(&m, "audio-branches.confirm"));
    assert_foreign_muted_pcm(&f.engine);
}
