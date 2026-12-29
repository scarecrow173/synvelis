//! Two same-name instances share their initial blob and have distinct owners.
use super::*;
use synvelis_project::{
    controller::PresetHistoryDirection::{self, Redo, Undo},
    preset_state::PresetStateBlobError,
};

#[test]
#[ignore = "requires the same-lock VST3 runner and stateful Single"]
fn real_stopped_sibling_preset_history_single() {
    alternate("test_stateful_single", PresetLayout::Single, 0);
}

#[test]
#[ignore = "requires the same-lock VST3 runner and stateful Distributed"]
fn real_stopped_sibling_preset_history_distributed() {
    alternate("test_stateful", PresetLayout::Distributed, 1);
}

// The origin seek drains one more block. An unchanged endpoint still owes
// us the last input and that silent drain. A new endpoint warms up instead.
fn play_and_stop(
    app: &SynvelisApp,
    pair: Pair,
    layout: PresetLayout,
    starts: &mut [u64; 2],
    gains: [f32; 2],
) -> [PluginHandle; 2] {
    let engine = app.routing_engine.as_ref().unwrap();
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    let generation = engine.receipt().unwrap().published_generation.unwrap();
    for i in 0..PRESET_LOOKAHEAD + 4 {
        let result = engine.run(1, PumpPolicy::Every(1)).unwrap();
        let (active, handles) = active_pair(app, pair);
        assert_eq!(active, generation);
        for ch in 0..2 {
            let calls = starts[ch] / PRESET_BLOCK as u64 + i as u64 + 1;
            await_submit(&host.borrow(), handles[ch], calls);
            let start = if i == 0 && starts[ch] != 0 {
                Some(PRESET_SPAN - PRESET_BLOCK)
            } else {
                i.checked_sub(PRESET_LOOKAHEAD).map(|k| k * PRESET_BLOCK)
            };
            assert_channel(&result.pcm[ch], ch, start, gains[ch]);
        }
    }
    engine.stop_manual_targeted_test_at_origin();
    let _ = engine.control_drain_observations();
    let (_, handles) = active_pair(app, pair);
    physical_drain(app, &host, generation, pair, *starts, PRESET_LOOKAHEAD + 5);
    for ch in 0..2 {
        starts[ch] += (PRESET_SPAN + PRESET_BLOCK) as u64;
        await_staged(
            &mut host.borrow_mut(),
            handles[ch],
            starts[ch] / PRESET_BLOCK as u64,
        );
        assert_eq!(
            actual_state(&host, handles[ch]),
            preset_blob(layout, gains[ch].into())
        );
    }
    handles
}

// The selected edge is between 0.75 and 0.5. Unity belongs to the
// retained sibling and to an older edge, never to either selected state.
fn reject_corrupt_sibling(
    app: &mut SynvelisApp,
    pair: Pair,
    direction: PresetHistoryDirection,
    blob: &std::path::Path,
    bytes: &[u8],
) {
    let before = app.workspace().session().controller();
    let lease = before.revision_lease();
    let revision = before.live_revision();
    let live = before.live().clone();
    let history: Vec<_> = before.history_states().cloned().collect();
    let handles = active_pair(app, pair);
    let receipt = app.routing_engine.as_ref().unwrap().receipt();
    assert_eq!(std::fs::read(blob).unwrap(), bytes);
    let mut corrupt = bytes.to_vec();
    corrupt[0] ^= 1;
    std::fs::write(blob, &corrupt).unwrap();
    let result = app.adopt_preset_history(direction);
    assert!(
        matches!(
            result,
            Err(crate::vstpreset::Vst3PresetApplyError::Domain(
                synvelis_project::Error::Validation(ref reason)
            )) if reason == &PresetStateBlobError::Integrity.to_string()
        ),
        "{result:?}"
    );
    assert!(lease.is_live());
    let after = app.workspace().session().controller();
    assert_eq!(after.live_revision(), revision);
    assert_eq!(after.live(), &live);
    assert!(after.history_states().eq(&history));
    assert_eq!(active_pair(app, pair), handles);
    assert_eq!(app.routing_engine.as_ref().unwrap().receipt(), receipt);
    assert_eq!(std::fs::read(blob).unwrap(), corrupt);
}

#[derive(Debug)]
enum Edit {
    Apply,
    History(PresetHistoryDirection),
}

fn move_history(app: &mut SynvelisApp, direction: PresetHistoryDirection, expected: ContentDigest) {
    let response = match direction {
        Undo => app.op_project_undo(),
        Redo => app.op_project_redo(),
    }
    .unwrap();
    let publication = &response["preset_publication"];
    assert_eq!(publication["state"], "published");
    assert_eq!(publication["digest"], expected.to_string());
    assert_eq!(
        publication["revision"],
        app.workspace().session().revision().0
    );
    let receipt = app.routing_engine.as_ref().unwrap().receipt().unwrap();
    assert_eq!(
        publication["generation"].as_u64(),
        receipt.published_generation
    );
}

fn alternate(name: &str, layout: PresetLayout, a: usize) {
    use Edit::{Apply, History};
    let b = 1 - a;
    let root = preset_scratch("sibling-history");
    let (entry, policy) = registered_policy(name);
    let path = root.path().join("actual");
    let (mut app, pair) = pair_app(&path, &entry, policy.clone());
    let bundle = path.join("project");
    let class = PresetClassId::from_native_descriptor_id(entry.descriptor.id).unwrap();
    let state = |gain: f32| preset_blob(layout, gain.into());
    let digest = |gain| ContentDigest::sha256(&state(gain));
    let unity = bundle
        .join("plugin-state/blobs")
        .join(sha256_hex(&state(1.0)));
    let mut starts = [0; 2];
    let mut gains = [1.0; 2];
    let mut handles = play_and_stop(&app, pair, layout, &mut starts, gains);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    let engine = app.routing_engine.as_ref().unwrap().clone();
    let mut authored = [false; 2];
    let mut roots = std::collections::BTreeSet::from([digest(1.0)]);

    for (op, ch, gain, refuse_next) in [
        (Apply, a, 0.5, None),
        (Apply, a, 0.75, None),
        (Apply, b, 0.25, None),
        (History(Undo), b, 1.0, Some(Undo)),
        (History(Undo), a, 0.5, None),
        (History(Undo), a, 1.0, None),
        (History(Redo), a, 0.5, Some(Redo)),
        (History(Redo), a, 0.75, None),
        (History(Redo), b, 0.25, None),
    ] {
        let other = 1 - ch;
        let retained = engine.control_endpoint_detach_token(pair[other].0).unwrap();
        let revision = app.workspace().session().revision();
        let generation = active_pair(&app, pair).0;
        eprintln!("{op:?} channel {ch}, generation {generation}, frames {starts:?}");
        match op {
            Apply => {
                let file = encode_v1(&state(gain), class, layout).unwrap();
                let id = pair[ch].1;
                let preview = app
                    .inspect_selected_vst3_preset(id, &entry, layout, file.as_slice())
                    .unwrap();
                let result = app
                    .apply_selected_vst3_preset(id, &entry, &preview, file.as_slice())
                    .unwrap();
                assert_eq!(result.processor, pair[ch].0);
                assert_eq!(result.previous_digest, digest(gains[ch]));
                assert_eq!(result.adopted_digest, digest(gain));
                roots.insert(digest(gain));
                authored[ch] = true;
            }
            History(direction) => move_history(&mut app, direction, digest(gain)),
        }
        let controller = app.workspace().session().controller();
        assert_eq!(controller.live_revision(), ProjectRevision(revision.0 + 1));
        assert_eq!(controller.retained_preset_state_digests(), roots);
        assert_eq!(saved_ref_digest(&app, pair[ch].0), digest(gain));
        if authored[other] {
            assert_eq!(saved_ref_digest(&app, pair[other].0), digest(gains[other]));
        }
        assert!(
            matches!(engine.receipt().unwrap().state, RoutingActivationState::Published { generation: new, .. } if new > generation)
        );
        assert_eq!(
            host.borrow().lifecycle_state(handles[ch]),
            Some(LifecycleState::Processing)
        );
        starts[ch] = 0;
        gains[ch] = gain;
        let next = play_and_stop(&app, pair, layout, &mut starts, gains);
        assert_ne!(next[ch], handles[ch]);
        assert_eq!(host.borrow().lifecycle_state(handles[ch]), None);
        assert_eq!(next[other], handles[other]);
        assert_eq!(
            engine.control_endpoint_detach_token(pair[other].0),
            Some(retained)
        );
        handles = next;
        if let Some(direction) = refuse_next {
            let bytes = state(1.0);
            reject_corrupt_sibling(&mut app, pair, direction, &unity, &bytes);
            // Exercise both unchanged processors with the blob still corrupt.
            assert_eq!(
                play_and_stop(&app, pair, layout, &mut starts, gains),
                handles
            );
            std::fs::write(&unity, bytes).unwrap();
        }
    }
    app.project_save().unwrap();
    drop((engine, host, app));
    let mut reopened = SynvelisApp::new(BackendReport::available("test", "sibling-history".into()));
    compose_product_routing_with_policy(&mut reopened, None, policy).unwrap();
    reopened.project_open(bundle.to_str().unwrap()).unwrap();
    for ch in 0..2 {
        assert_eq!(saved_ref_digest(&reopened, pair[ch].0), digest(gains[ch]));
    }
    play_and_stop(&reopened, pair, layout, &mut [0; 2], gains);
}
