//! Candidate-only failures after a stopped Apply or Undo reaches the
//! prospective graph's actual Dedicated instance.

use super::*;
use crate::engine::PresetPublicationError;
use ruviform_observability::{
    collector::{Collector, CollectorConfig, CollectorRegistrar},
    source::{MetricSource, ObservationRegistrar, RegistrationError, RegistrationLease},
};
use ruviform_plugin_host::RunnerSharing;
use std::{
    sync::{Arc, Once},
    time::{Duration, Instant},
};
use synvelis_player::routing_engine::RoutingPrecommitError;
use synvelis_project::{
    RoutingFault,
    plugin_state::{PluginStateOutcome, parse_plugin_state_manifest},
    store::ProjectStore,
};
use synvelis_test_support::vst3_restore::{
    RestoreFault, RestoreGate,
    dynamic_parameters::{CHANGED, SAME, UNAVAILABLE, single_blob},
};

// Only the graph host has this registrar. Its first new instance consumes
// the Initialized qualification marker before the Activated restore.
struct CandidateRegistrar {
    first: Once,
    gate: RestoreGate,
    collector: CollectorRegistrar,
}

impl ObservationRegistrar for CandidateRegistrar {
    fn register(&self, source: MetricSource) -> Result<RegistrationLease, RegistrationError> {
        self.first.call_once(|| self.gate.block_after_restore());
        self.collector.register(source)
    }
}

// The product destroys a failed slot before its queued notification can be
// read. Keep one independent instance alive to verify the actual exit.
#[test]
#[ignore = "requires same-lock generic VST3 runner and test_stateful restore barrier"]
fn activated_restore_hook_crash_reports_child_exit() {
    RestoreGate::run(|gate| {
        let (entry, mut spec) = registered_route("test_stateful");
        spec.command_timeout = RestoreFault::Crash.command_timeout();
        let mut host = PluginHost::new();
        host.register_out_of_process(spec).unwrap();
        let HostReply::Instantiated { handle } =
            host.instantiate_dedicated(entry.descriptor.id).unwrap()
        else {
            panic!("Dedicated test_stateful");
        };
        assert_eq!(host.runner_sharing(handle), Ok(RunnerSharing::Dedicated));
        host.execute(HostCommand::Initialize { handle }).unwrap();
        host.execute(HostCommand::Activate {
            handle,
            config: ProcessConfig::new(
                SampleRate::new(48_000).unwrap(),
                1,
                u32::try_from(PRESET_BLOCK).unwrap(),
            )
            .unwrap(),
        })
        .unwrap();
        let restore = || HostCommand::RestoreState {
            handle,
            bytes: preset_blob(PresetLayout::Distributed, 0.5),
        };
        assert_eq!(host.execute(restore()), Ok(HostReply::Ok));
        assert_eq!(
            host.lifecycle_state(handle),
            Some(LifecycleState::Activated)
        );
        gate.block_after_restore();
        assert_eq!(host.execute(restore()), Err(HostError::Ipc));
        let deadline = Instant::now() + Duration::from_secs(5);
        let notice = loop {
            if let Some(notice) = host.try_recv_notification() {
                break notice;
            }
            assert!(Instant::now() < deadline, "runner exit not observed");
            std::thread::sleep(Duration::from_millis(5));
        };
        let HostNotification::InstanceFailed {
            handle: failed,
            cause,
            exit,
            ..
        } = notice
        else {
            panic!("unexpected runner notification: {notice:?}");
        };
        assert_eq!(failed, handle);
        assert!(matches!(
            cause,
            FailureCause::Transport | FailureCause::ExitObserved
        ));
        assert!(
            exit.code.is_some_and(|code| code != 0) || exit.signal.is_some(),
            "{notice:?}"
        );
        assert_eq!(host.lifecycle_state(handle), Some(LifecycleState::Failed));
        let record = host.diagnostics_for_handle(handle).unwrap();
        assert!(record.cleanup_error.is_none());
        assert!(
            String::from_utf8_lossy(&record.stderr.bytes).contains("ABI state gate never released")
        );
        eprintln!("Activated test_stateful restore: {notice:?}");
        gate.release_after_fault();
        host.execute(HostCommand::Destroy { handle }).unwrap();
        assert_eq!(host.lifecycle_state(handle), None);
    });
}

fn save_stopped_owner(app: &mut SynvelisApp, processor: ProcessorId) -> PluginHandle {
    let old = drive_new_generation_pcm(app, processor, 1.0);
    stop_at_origin(app);
    // The manual seek submits a final drain block. A BestEffort save
    // racing that block can make the child reject it before Apply starts.
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let audio = host.borrow().audio_counters(old).unwrap();
        assert_eq!(audio.dropped_submits, 0);
        assert_eq!(audio.child_rejected_completions, 0);
        if audio.completed_blocks == audio.submitted_blocks {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "unsettled before save: {audio:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    app.project_save().unwrap();
    old
}

fn saved_heads(app: &SynvelisApp, expected: &[u8]) -> (String, String, Vec<u8>) {
    let project = app.store.as_ref().unwrap();
    let project_head = project.head().unwrap().unwrap();
    let store = project.plugin_state_store().unwrap();
    let head = store.head().unwrap().unwrap();
    let manifest = store.read_manifest(&head).unwrap();
    let saved = parse_plugin_state_manifest(&manifest).unwrap();
    assert_eq!(saved.project_head.as_ref(), Some(&project_head));
    let [entry] = saved.entries.as_slice() else {
        panic!("one saved processor");
    };
    let PluginStateOutcome::Captured { blob_digest, .. } = &entry.outcome else {
        panic!("missing saved state: {:?}", entry.outcome);
    };
    assert_eq!(blob_digest, &ContentDigest::sha256(expected));
    assert_eq!(store.read_blob(blob_digest).unwrap(), expected);
    (project_head, head, manifest)
}

fn assert_candidate_retired(collector: &mut Collector) {
    collector.poll(Instant::now()).unwrap();
    let health = collector.health();
    assert!(health.registered_total > 0);
    assert_eq!(health.registration_rejected_total, 0);
    assert_eq!(health.abandoned_sources_total, 0);
    assert_eq!(health.sources_active, 0);
    assert_eq!(health.sources_removed_total, health.registered_total);
}

// PriorAuthorityUnverified can wrap the same cause. Only a clean refusal
// preserves the authority of the original graph.
fn unavailable_candidate() -> String {
    let error = PresetPublicationError::Routing(RoutingPrecommitError::Routing(
        RoutingFault::PluginUnavailable,
    ));
    format!("{error:?}")
}

fn run_refusal(gate: &RestoreGate, fault: RestoreFault) {
    let (entry, mut spec) = registered_route("test_stateful");
    spec.command_timeout = fault.command_timeout();
    let policy = routing_policy(spec);
    let scratch = synvelis_test_support::test_tmp_dir()
        .join(format!("sv1477-restore-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    let _remove = PresetScratch(scratch.clone());
    let bundle = scratch.join("project");
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1477".to_owned()));
    app.project_new(bundle.to_str().unwrap(), Some("restore fault"))
        .unwrap();
    let (processor, selected) = add_pcm_track(&mut app, &scratch, &entry);
    add_gain_target(&mut app, processor, 0);
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
    let old = save_stopped_owner(&mut app, processor);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();

    let layout = PresetLayout::Distributed;
    let before = preset_blob(layout, 1.0);
    let saved = saved_heads(&app, &before);
    let class = PresetClassId::from_native_descriptor_id(entry.descriptor.id).unwrap();
    let bytes = preset_blob(layout, 0.5);
    let file = encode_v1(&bytes, class, layout).unwrap();
    let preview = app
        .inspect_selected_vst3_preset(selected, &entry, layout, file.as_slice())
        .unwrap();
    let (sibling, sibling_state) = bundled_sibling(&mut host.borrow_mut(), old, &entry);
    gate.assert_no_restore();
    let mut collector = Collector::new(CollectorConfig::default()).unwrap();
    host.borrow_mut()
        .set_observation_registrar(Some(Arc::new(CandidateRegistrar {
            first: Once::new(),
            gate: gate.clone(),
            collector: collector.registration_port(),
        })));
    assert_stopped_owner_survives(&mut app, processor, old, &before, |app| {
        let result = app.apply_selected_vst3_preset(selected, &entry, &preview, file.as_slice());
        assert!(
            matches!(&result, Err(Vst3PresetApplyError::Publication(reason))
                if reason == &unavailable_candidate()),
            "{result:?}"
        );
        gate.release_after_fault();
    });
    assert_candidate_retired(&mut collector);
    assert_eq!(saved_heads(&app, &before), saved);
    assert_eq!(
        host.borrow().runner_sharing(old),
        Ok(RunnerSharing::Bundled { co_residents: 1 })
    );
    assert_eq!(
        host.borrow().lifecycle_state(sibling),
        Some(LifecycleState::Initialized)
    );
    assert_eq!(
        host.borrow_mut()
            .execute(HostCommand::SaveState { handle: sibling }),
        Ok(HostReply::State {
            bytes: sibling_state
        })
    );

    stop_at_origin(&app);
    let applied = app
        .apply_selected_vst3_preset(selected, &entry, &preview, file.as_slice())
        .unwrap();
    assert_eq!(applied.adopted_digest, ContentDigest::sha256(&bytes));
    let live = check_adoption(&app, processor, Some(old), 1, &bytes, 0.5);
    assert_eq!(
        host.borrow().runner_sharing(live),
        Ok(RunnerSharing::Dedicated)
    );
    assert!(collector.health().sources_active > 0);
    host.borrow_mut()
        .execute(HostCommand::Destroy { handle: sibling })
        .unwrap();
}

#[test]
#[ignore = "requires same-lock generic VST3 runner and test_stateful restore barrier"]
fn prestart_restore_crash_rejects_apply_and_preserves_live_owner() {
    RestoreGate::run(|gate| run_refusal(gate, RestoreFault::Crash));
}

#[test]
#[ignore = "requires same-lock generic VST3 runner and test_stateful restore barrier"]
fn prestart_restore_timeout_rejects_apply_and_preserves_live_owner() {
    RestoreGate::run(|gate| run_refusal(gate, RestoreFault::Timeout));
}

fn check_dynamic_undo(payload: [u8; 7]) {
    let (entry, policy) = registered_policy("test_dynamic_params");
    let scratch = synvelis_test_support::test_tmp_dir().join(format!(
        "sv1477-dynamic-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&scratch).unwrap();
    let _remove = PresetScratch(scratch.clone());
    let bundle = scratch.join("project");
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1477".to_owned()));
    app.project_new(bundle.to_str().unwrap(), Some("dynamic preset"))
        .unwrap();
    let (processor, _) = add_pcm_track(&mut app, &scratch, &entry);
    let before = single_blob(SAME);
    let prior = single_blob(payload);
    let previous = seed_preset_undo(
        &mut app,
        processor,
        Vst3PresetStateLayout::Single,
        &prior,
        &before,
    );
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
    let old = save_stopped_owner(&mut app, processor);
    let saved = saved_heads(&app, &before);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    assert_eq!(
        host.borrow().runner_sharing(old),
        Ok(RunnerSharing::Dedicated)
    );
    let mut collector = Collector::new(CollectorConfig::default()).unwrap();
    host.borrow_mut()
        .set_observation_registrar(Some(Arc::new(collector.registration_port())));
    assert_stopped_owner_survives(&mut app, processor, old, &before, |app| {
        let error = app.op_project_undo().unwrap_err();
        let expected = Vst3PresetApplyError::Publication(unavailable_candidate());
        assert_eq!(error.message, format!("preset undo: {expected:?}"));
        assert!(
            app.workspace()
                .session()
                .controller()
                .preset_history_pending(Undo)
        );
    });
    assert_candidate_retired(&mut collector);
    assert_eq!(saved_heads(&app, &before), saved);
    let store = app.store.as_ref().unwrap().plugin_state_store().unwrap();
    assert_eq!(previous.read_verified(&store).unwrap(), prior);
}

#[test]
#[ignore = "requires same-lock generic VST3 runner and test_dynamic_params"]
fn prestart_changed_parameters_reject_undo_and_preserve_saved_state() {
    check_dynamic_undo(CHANGED);
}

#[test]
#[ignore = "requires same-lock generic VST3 runner and test_dynamic_params"]
fn prestart_unavailable_parameters_reject_undo_and_preserve_saved_state() {
    check_dynamic_undo(UNAVAILABLE);
}
