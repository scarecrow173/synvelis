//! The session's stopped flag cannot fence a continuously pumped RT owner.
use super::*;
use ruviform_plugin_host::{ProcessOutcomeProvenance, ProcessOutcomeSubstitution};
use std::sync::atomic::{AtomicUsize, Ordering};

fn split_fixture() -> (ProjectFixture, SessionRoutingSplit) {
    let (mut f, policy) = ProjectFixture::new("split", PresetLayout::Single);
    let routes = policy.rebuild_plugins().unwrap();
    let processors =
        processors_for_routes(routes.plugins, routes.out_of_process, routes.boundaries).unwrap();
    let config = product_engine_config(f.root.0.join("project/media"));
    let mut split = finish_split_composition(&mut f.app, config, processors);
    let session = f.app.workspace().session();
    split.control.on_project_revision_for_owner(
        session.project(),
        session.revision(),
        &session.controller().baseline_identity(),
    );
    (f, split)
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful_single"]
fn real_split_callback_remains_playable_while_stopped_adoption_is_refused() {
    let (
        mut f,
        SessionRoutingSplit {
            control,
            mut callback,
        },
    ) = split_fixture();
    let session = f.app.workspace().session();
    let device = control.device_input().unwrap();
    let blocks = PRESET_SPAN / PRESET_BLOCK;
    assert!(control.pump_prefetch() > 0);
    let mut pcm = std::array::from_fn(|_| vec![0.0_f32; PRESET_SPAN * 2]);
    let project = session.project().clone();
    let lease = session.controller().revision_lease();
    f.app.transport_set(true);
    let completed = AtomicUsize::new(0);
    let (generation, token) = std::thread::scope(|scope| {
        let progress = &completed;
        let planes = &mut pcm;

        let thread = scope.spawn(move || {
            // RF snapshot readers need one plan read on the callback
            // thread during setup. No audio is processed or discarded.
            drop(callback.rt().output_reader(device).unwrap());
            for block in 0..2 * blocks {
                // Simulate the device interval outside each measured callback.
                std::thread::sleep(Duration::from_millis(20));

                let info = allocation_counter::measure(|| {
                    callback.process(PRESET_BLOCK).unwrap();
                    let output = callback.rt().output_reader(device).unwrap();
                    let start = block * PRESET_BLOCK;
                    for (channel, plane) in planes.iter_mut().enumerate() {
                        plane[start..start + PRESET_BLOCK].copy_from_slice(
                            &output.data.channel(channel).unwrap()[..PRESET_BLOCK],
                        );
                    }
                });
                assert_eq!(
                    (info.count_total, info.count_current),
                    (0, 0),
                    "block {block}"
                );
                progress.store(block + 1, Ordering::Release);
            }
            callback
        });

        for block in 0..blocks {
            wait_for(|| completed.load(Ordering::Acquire) > block);
            let _ = control.pump_prefetch();
        }
        let graph = control.poll_activation().unwrap();
        let generation = graph.observed_active_generation.unwrap();
        let [endpoint] = control.plugin_state_handles(generation)[..] else {
            panic!("expected the active split attachment");
        };
        let token = control.control_endpoint_detach_token(f.processor).unwrap();
        let preview = f.select();
        // A stopped session must not issue even a preparatory host command.
        let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
        let held = host.borrow_mut();
        wait_for(|| completed.load(Ordering::Acquire) > blocks);
        f.app.transport_set(false);
        assert!(matches!(
            f.apply(&preview),
            Err(Vst3PresetApplyError::UnsupportedBoundary)
        ));
        // At most one block was already in progress at refusal.
        let before = completed.load(Ordering::Acquire);
        wait_for(|| completed.load(Ordering::Acquire) >= before + 2);
        let _callback = thread.join().unwrap();
        assert_eq!(
            held.lifecycle_state(endpoint.handle),
            Some(LifecycleState::Processing)
        );
        (generation, token)
    });
    assert!(lease.is_live());
    assert_eq!(f.app.workspace().session().project(), &project);
    assert_eq!(control.rt_status().active_generation, generation);
    assert_eq!(
        control.control_endpoint_detach_token(f.processor),
        Some(token)
    );
    f.app.drain_control_reports();
    let outcomes = f.app.last_control_drain().process_outcomes;
    assert_eq!(outcomes.outcomes.len(), 2 * blocks);
    for (block, observation) in outcomes.outcomes.iter().enumerate() {
        assert_eq!(observation.endpoint_detach_token, Some(token));
        assert_eq!(observation.generation, generation);
        assert_eq!(observation.report.start, (block * PRESET_BLOCK) as u64);
        assert_eq!(
            observation.report.provenance,
            if block < PRESET_LOOKAHEAD {
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
            } else {
                ProcessOutcomeProvenance::Observed
            }
        );
    }
    assert_preset_pcm(&pcm, PRESET_SPAN * 2, 0, 0, 1.0);
}
