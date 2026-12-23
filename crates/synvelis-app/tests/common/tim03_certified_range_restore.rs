//! Real saved-state round trip on the same certified, bundled L1 processor.
//! The user-facing quiesced restore must preserve the measured admission rule.
use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use ruviform_media_core::MediaTime;
use ruviform_plugin_core::{
    LifecycleState, ParamWriteMeans, ParameterEnumerationStatus, PluginArtifactIdentity,
    PluginHostMode, StateCaptureProvenance,
};
use synvelis_app::composition::{
    StatefulRoutingComposition, compose_routing_engine_with_certified_process_ranges,
};
use synvelis_player::FastControlWrite;
use synvelis_player::plugin_state::PluginStateEndpoint;
use synvelis_player::process_boundary::{DegradedConsent, ProcessBoundaryError};
use synvelis_player::routing_control::FastControlOutcome;
use synvelis_project::{
    AutomationTimeScope, ControlOwner, ParamMapping, ParameterRole, TargetCapability, ValueKind,
};

use super::*;

// No background driver in this harness: after the last synchronous driver run,
// all submits must actually finish before the control lane may stop the child.
fn quiesce(c: &StatefulRoutingComposition, endpoint: PluginStateEndpoint) {
    let limit = Instant::now() + Duration::from_secs(5);
    loop {
        let a = c.observer().audio_counters(endpoint.handle).unwrap();
        assert_eq!(
            (
                a.dropped_submits,
                a.results_failed_observed,
                a.results_dropped
            ),
            (0, 0, 0)
        );
        if a.completed_blocks == a.submitted_blocks {
            return;
        }
        assert!(
            Instant::now() < limit,
            "last child call still in flight: {a:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub(super) fn exercise(probe: &FixtureProbe, runner: &OsStr) {
    let descriptor = descriptor_named(probe, "test_stateful");
    let (app, c, proc, target) = setup(probe, runner, descriptor);
    let engine = c.engine();
    let (gen_id, _) = activate_generation_paced(engine, "certified stateful activation");
    let project = app.workspace().session().project();
    let eps = engine.plugin_state_handles(gen_id);
    assert_eq!(eps.len(), 1);
    let ep = eps[0];
    assert_eq!(ep.processor, proc);
    let token = engine.control_endpoint_detach_token(proc).unwrap();
    engine
        .control_apply_transport(project, proc, &[TransportApplicationCommand::Play], None)
        .unwrap();
    run_blocks(engine, 6, 256);
    quiesce(&c, ep);
    let (before, identity) = c.capture_plugin_state(gen_id, ep).unwrap();
    assert_ne!(before.bytes, [] as [u8; 0]);
    assert!(matches!(
        before.provenance,
        StateCaptureProvenance::Unverified {
            lifecycle: LifecycleState::Processing
        }
    ));
    check_identity(probe, &descriptor, &identity);

    write_and_check_changed_pcm(&app, &c, ep, target);
    let (other, other_id) = c.capture_plugin_state(gen_id, ep).unwrap();
    assert_eq!(other_id, identity);
    assert_ne!(
        other.bytes, before.bytes,
        "state did not change on real instance"
    );

    let (status, _) = c
        .restore_plugin_state_quiesced(gen_id, ep, project, before.bytes.clone())
        .unwrap();
    assert!(
        matches!(status, ParameterEnumerationStatus::Current(_)),
        "no restored parameter authority: {status:?}"
    );
    assert_eq!(
        c.observer().lifecycle_state(ep.handle),
        Some(LifecycleState::Processing)
    );
    assert_eq!(engine.control_generation(), Some(gen_id));
    let live = engine.plugin_state_handles(gen_id);
    assert_eq!(live.len(), 1);
    assert_eq!((live[0].processor, live[0].handle), (proc, ep.handle));
    assert_eq!(engine.control_endpoint_detach_token(proc), Some(token));
    let (after, after_id) = c.capture_plugin_state(gen_id, ep).unwrap();
    assert!(matches!(
        after.provenance,
        StateCaptureProvenance::Unverified {
            lifecycle: LifecycleState::Processing
        }
    ));
    assert_eq!(
        after_id, identity,
        "restore changed a provenance dimension or instance"
    );
    assert_eq!(
        after.bytes, before.bytes,
        "opaque captured state did not round trip"
    );

    let retained = engine.control_apply_transport_scheduled(
        project,
        proc,
        &scheduled_request(8 * i64::from(PROJECT_PPQN) - 288, 100),
    );
    assert!(
        matches!(
            retained,
            Err(TransportApplicationError::Boundary(
                BoundaryStageError::Session(BoundarySessionError::Evaluate(
                    ProcessBoundaryError::DeferralExceeded { boundary: 100 }
                ))
            ))
        ),
        "restored W256/B100 accepted without the required 28 frames of consent: {retained:?}"
    );

    check_resumed_pcm(&c, ep);
    println!(
        "SV127_CERTIFIED_RESTORE {}",
        json!({
            "format":probe.format,"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
            "runner_sha256":file_facts(Path::new(runner)).1,"fixture_sha256":probe.sha256,
            "sdk":ruviform_revision(),"descriptor":descriptor.id,"adapter":identity.adapter_revision.value(),
            "generation":gen_id,"instance":identity.instance.value().unwrap().token,
            "state_bytes":after.bytes.len(),"changed_before_restore":true,"matched_after_restore":true,
            "matched_readback_frames_per_channel":256,"callback_frames":256,"requested_boundary":100,"consent":27,
            "result":"DeferralExceeded","same_processor_handle_and_attach":true
        })
    );
}

fn setup(
    probe: &FixtureProbe,
    runner: &OsStr,
    descriptor: ruviform_plugin_core::PluginDescriptor,
) -> (
    SynvelisApp,
    StatefulRoutingComposition,
    ProcessorId,
    synvelis_project::ParameterTargetId,
) {
    let range = certified_range_probe::qualify_stateful(probe, runner);
    let root = scratch(&format!("{}-certified-stateful-restore", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "certified-stateful-restore".to_owned(),
    ));
    let ctl = app.workspace_mut().session_mut().controller_mut();
    let (_, strip, lane) = add_track_strip(ctl);
    let proc = insert_processor(ctl, strip, descriptor.name, descriptor.id);
    let imported = import_constant_stereo(ctl, &root);
    add_clip(
        ctl,
        lane,
        imported.commit.source_id,
        0,
        SOURCE_FRAMES as u64,
        0,
    );
    let gain = gain_param();
    apply(
        ctl,
        ProjectOp::AddParameterTarget {
            name: "test_stateful gain".into(),
            owner: ControlOwner::Processor(proc),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            base: 0.5,
            capability: Some(TargetCapability {
                param_id: gain.id.0,
                flags_bits: gain.flags.bits(),
                min_value: gain.min_value,
                max_value: gain.max_value,
                default_value: gain.default_value,
            }),
        },
    );
    let target = ctl
        .live()
        .control
        .targets
        .values()
        .find(|t| t.owner == ControlOwner::Processor(proc))
        .unwrap()
        .id;
    let mut boundary = boundary_declaration();
    boundary.consent = Some(DegradedConsent::grant(27));
    let c = compose_routing_engine_with_certified_process_ranges(
        &mut app,
        session_config_with_block_frames(root.join("media"), 256),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(descriptor, runner.to_owned()),
            params: vec![gain],
        }],
        vec![(proc, boundary, range)],
    )
    .unwrap();
    let rev = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "restore-range".into(),
            },
            rev,
        )
        .unwrap();
    (app, c, proc, target)
}

fn write_and_check_changed_pcm(
    app: &SynvelisApp,
    c: &StatefulRoutingComposition,
    ep: PluginStateEndpoint,
    target: synvelis_project::ParameterTargetId,
) {
    let engine = c.engine();
    let proc = ep.processor;
    let project = app.workspace().session().project();
    // Alter the real instance first. Reloading the defaults into an unchanged
    // default fixture is not evidence that a restore delivered any state.
    let pos = engine
        .with_control_dispatch(|d| {
            let span = d.last_observed_span(proc).expect("physical callback span");
            span.ctx.position_at_offset(span.frames()).value() + 512
        })
        .unwrap();
    let write = FastControlWrite {
        target,
        value: 0.25,
        means: ParamWriteMeans::TimedEvent,
        position: MediaTime::new(pos, frame_base()),
        project_revision: app.workspace().session().revision(),
        transport_generation: None,
    };
    assert!(matches!(
        engine.control_fast_control(project, write).unwrap(),
        FastControlOutcome::Delivered
    ));
    let altered = run_blocks(engine, 10, 256);
    for (samples, want) in altered.pcm.iter().zip([INPUT * 0.5, -INPUT * 0.5]) {
        assert!(
            samples[samples.len() - 256..]
                .iter()
                .all(|&x| (x - want).abs() <= TOLERANCE),
            "submitted parameter was not heard in the real stateful output"
        );
    }
    quiesce(c, ep);
}

fn check_resumed_pcm(c: &StatefulRoutingComposition, ep: PluginStateEndpoint) {
    let engine = c.engine();
    // Wait past four callback windows (2 x certified maximum 512) before the
    // product readback. Check a whole block and require the observed real leg.
    let _ = run_blocks(engine, 6, 256);
    quiesce(c, ep);
    let before_counts = c.observer().audio_counters(ep.handle).unwrap();
    let output = run_blocks(engine, 1, 256);
    quiesce(c, ep);
    let counts = c.observer().audio_counters(ep.handle).unwrap();
    assert_eq!(counts.submitted_blocks, before_counts.submitted_blocks + 1);
    assert_eq!(counts.completed_blocks, before_counts.completed_blocks + 1);
    assert_eq!(
        counts.passthrough_submits,
        before_counts.passthrough_submits
    );
    for (samples, want) in output.pcm.iter().zip([INPUT, -INPUT]) {
        assert_eq!(samples.len(), 256);
        assert!(
            samples.iter().all(|&x| (x - want).abs() <= TOLERANCE),
            "restored unity PCM not delivered"
        );
    }
}

fn check_identity(
    probe: &FixtureProbe,
    descriptor: &ruviform_plugin_core::PluginDescriptor,
    identity: &ruviform_plugin_core::PluginProvenance,
) {
    assert_eq!(
        identity.host_mode.value(),
        Some(&PluginHostMode::OutOfProcess)
    );
    assert_eq!(identity.abi.value().map(String::as_str), Some(probe.format));
    assert_eq!(
        identity.artifact.value(),
        Some(&PluginArtifactIdentity::BinarySha256(probe.sha256.clone()))
    );
    assert!(identity.descriptor.value().unwrap().matches(descriptor));
    assert_ne!(identity.adapter_revision.value().unwrap(), "");
    assert_ne!(identity.instance.value().unwrap().token, "");
}
