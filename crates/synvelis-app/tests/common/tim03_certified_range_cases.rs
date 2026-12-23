//! Native ABI acceptance for the processor-scoped constrained activation.
//! Both explicit consent and its absence are tested through the product graph.
use std::ffi::OsStr;

use ruviform_media_core::ApplyDegradation;
use synvelis_app::composition::{
    StatefulRoutingComposition, compose_routing_engine_with_certified_process_ranges,
};
use synvelis_player::host::CertifiedProcessRange;
use synvelis_player::process_boundary::{DegradedConsent, ProcessBoundaryError};

use super::*;

pub(super) fn exercise(probe: &FixtureProbe, runner: &OsStr) {
    let range = certified_range_probe::qualify(probe, runner);
    exercise_environment(probe, runner, range.clone());
    exercise_without_consent(probe, runner, range.clone());
    for budget in [27, 28] {
        exercise_budget::<256, 512, 100, 128>(probe, runner, range.clone(), budget);
    }
    let short = certified_range_probe::qualify_w100(probe, runner);
    for budget in [9, 10] {
        exercise_budget::<100, 100, 40, 50>(probe, runner, short.clone(), budget);
    }
}

// Isolate the processor registration check from the unrelated session media-rate
// gate. This wraps the real product host and forwards a genuine request lowered
// by a 48 kHz session. The negative controls vary exactly one request field.
struct EnvironmentProbe {
    host: synvelis_player::host::PluginHostProcessors,
    observed: std::rc::Rc<std::cell::Cell<bool>>,
}

impl synvelis_player::host::ProcessorHost for EnvironmentProbe {
    fn connect(
        &mut self,
        request: synvelis_player::host::ProcessorConnectRequest,
    ) -> Result<
        synvelis_player::host::ProcessorConnection,
        synvelis_player::host::ProcessorConnectError,
    > {
        use synvelis_player::host::{ProcessorConnectError, ProcessorHost};
        assert_eq!(request.max_frames, 256);
        assert_eq!(request.port_format.sample_rate.get(), 48_000);
        for (rate, frames) in [(44_100, 256), (48_000, 128)] {
            let mut changed = request.clone();
            changed.port_format.sample_rate = ruviform_audio_core::SampleRate::new(rate).unwrap();
            changed.max_frames = frames;
            assert!(matches!(
                ProcessorHost::connect(&mut self.host, changed),
                Err(ProcessorConnectError::CapabilityUnsupported)
            ));
        }
        let result = ProcessorHost::connect(&mut self.host, request)?;
        assert!(!self.observed.replace(true));
        Ok(result)
    }
}

fn exercise_environment(probe: &FixtureProbe, runner: &OsStr, range: CertifiedProcessRange) {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let root = scratch(&format!("{}-certified-geometry-controls", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "certified-geometry-controls".to_owned(),
    ));
    let id = build_project(&mut app, &root, instrument.id);
    let mut host = synvelis_player::host::PluginHostProcessors::product_with_out_of_process(
        Vec::new(),
        [OutOfProcessSpec::new(instrument, runner.to_owned())],
    )
    .unwrap();
    host.register_certified_process_range(id, boundary_declaration(), range);
    let observed = std::rc::Rc::new(std::cell::Cell::new(false));
    let engine = synvelis_app::SessionRoutingEngine::new(session_config_with_block_frames(
        root.join("media"),
        256,
    ));
    engine.set_processor_host(Box::new(EnvironmentProbe {
        host,
        observed: std::rc::Rc::clone(&observed),
    }));
    app.attach_routing_engine(engine.clone());
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "certified-geometry-controls".into(),
            },
            revision,
        )
        .unwrap();
    let (generation, _) = activate_generation_paced(
        &engine,
        "qualified matching processor attaches after refusals",
    );
    assert!(observed.get());
    assert_eq!(engine.plugin_state_handles(generation).len(), 1);
    println!(
        "SV127_CERTIFIED_ENV format={} rejected=44100/256,48000/128 accepted=48000/256 native_handles=1",
        probe.format
    );
}

fn product<const W: usize>(
    probe: &FixtureProbe,
    runner: &OsStr,
    range: CertifiedProcessRange,
    budget: Option<u32>,
) -> (SynvelisApp, StatefulRoutingComposition, ProcessorId, u64) {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let label = budget.map_or_else(|| "no-consent".to_owned(), |n| format!("budget-{n}"));
    let root = scratch(&format!("{}-qualified-range-W{W}-{label}", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-range-{}", probe.format),
    ));
    let processor = build_project(&mut app, &root, instrument.id);
    let mut declaration = boundary_declaration();
    declaration.consent = budget.map(DegradedConsent::grant);
    let composition = compose_routing_engine_with_certified_process_ranges(
        &mut app,
        session_config_with_block_frames(root.join("media"), W),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(instrument, runner.to_owned()),
            params: Vec::new(),
        }],
        vec![(processor, declaration, range)],
    )
    .expect("register certified runtime range");
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: format!("range-{}-{label}", probe.format),
            },
            revision,
        )
        .unwrap();
    let (generation, _) =
        activate_generation_paced(composition.engine(), "qualified process range activation");
    // Six whole callbacks cover the two-block activation-maximum lookahead of both measured geometries.
    run_blocks(composition.engine(), 6, W);
    let _ = composition.engine().control_drain_observations();
    (app, composition, processor, generation)
}

fn drain(
    app: &SynvelisApp,
    c: &StatefulRoutingComposition,
    processor: ProcessorId,
    generation: u64,
) -> Vec<(u64, u32, ProcessOutcomeProvenance)> {
    let r = c
        .engine()
        .control_drain_reports_with_project(c.report_drain(), app.workspace().session().project())
        .unwrap()
        .report
        .process_outcomes;
    assert!(r.attached && !r.generation_gated && !r.inactive_gated);
    assert_eq!(r.generation, Some(generation));
    let b: Vec<_> = r
        .loss_brackets
        .iter()
        .filter(|b| b.processor == processor)
        .collect();
    assert!(
        matches!(b.as_slice(),[b] if b.outcome_overflows_before==0 && b.outcome_overflows_after==0 && b.loss_while_draining==0 && b.loss_since_previous_drain.unwrap_or(0)==0)
    );
    r.outcomes
        .into_iter()
        .filter(|x| x.processor == processor)
        .map(|o| {
            assert_eq!(o.generation, generation);
            (o.report.start, o.report.frames, o.report.provenance)
        })
        .collect()
}

fn expect_stereo_extent(report: &synvelis_player::driver::PlayReport, frames: usize) {
    assert_eq!(report.frames, u64::try_from(frames).unwrap());
    assert_eq!(report.pcm.len(), 2);
    assert!(report.pcm.iter().all(|channel| channel.len() == frames));
}

fn assert_group_receipts(
    staged: &synvelis_app::engine::ScheduledTransportApplicationReport,
    receipts: &[ruviform_media_core::AppliedReceipt],
    next: u64,
    requested_offset: u64,
    applied_offset: u64,
) {
    let correlated: Vec<_> = receipts
        .iter()
        .filter(|r| r.correlation.is_some())
        .collect();
    assert_eq!(correlated.len(), 9);
    assert_eq!(staged.commands.len(), 3);
    for command in &staged.commands {
        let statuses: Vec<_> = correlated
            .iter()
            .filter(|r| r.correlation == Some(command.correlation))
            .map(|r| r.status)
            .collect();
        assert_eq!(
            statuses,
            [
                ApplyStatus::Requested,
                ApplyStatus::Pending,
                ApplyStatus::Applied
            ]
        );
    }
    let terminal: Vec<_> = correlated
        .into_iter()
        .filter(|r| r.status == ApplyStatus::Applied)
        .collect();
    assert_eq!(terminal.len(), 3, "all three grouped commands");
    for (r, command) in terminal.iter().zip(&staged.commands) {
        assert_eq!(r.reason, None);
        assert_eq!(r.correlation, Some(command.correlation));
        assert_eq!(r.requested_frame.epoch(), staged.call_start.epoch());
        assert_eq!(r.requested_frame.frame(), next + requested_offset);
        let applied = r.applied_frame.unwrap();
        assert_eq!(applied.epoch(), staged.call_start.epoch());
        assert_eq!(applied.frame(), next + applied_offset);
        if requested_offset == applied_offset {
            assert_eq!(r.degradation, None);
        } else {
            assert!(
                matches!(r.degradation, Some(ApplyDegradation::DeferredApply { requested, applied })
                    if requested == r.requested_frame && Some(applied) == r.applied_frame)
            );
        }
    }
}

fn expect_unchanged_callbacks<const W: usize>(
    physical: &[(u64, u32, ProcessOutcomeProvenance)],
    next: u64,
    blocks: usize,
) {
    let expected: Vec<_> = (0..blocks)
        .map(|index| {
            (
                next + u64::try_from(index * W).unwrap(),
                u32::try_from(W).unwrap(),
                ProcessOutcomeProvenance::Observed,
            )
        })
        .collect();
    assert_eq!(
        physical, expected,
        "rejection changed physical callback geometry"
    );
}

// Consent governs moving the transport request, not the ability to use the
// measured geometry. Use the same live processor before and after the refusal.
fn exercise_without_consent(probe: &FixtureProbe, runner: &OsStr, range: CertifiedProcessRange) {
    let (app, composition, processor, generation) = product::<256>(probe, runner, range, None);
    let engine = composition.engine();
    let project = app.workspace().session().project();
    let before = drain(&app, &composition, processor, generation);
    let &(at, len, _) = before
        .last()
        .expect("active callback before refused request");
    let next = at + u64::from(len);
    let delta = 288;
    let position = 8 * i64::from(PROJECT_PPQN) - delta;
    let request = |boundary| scheduled_request(position, boundary);
    let refused = engine
        .control_apply_transport_scheduled(project, processor, &request(100))
        .expect_err("impermissible 100+156 must not be silently deferred");
    assert!(matches!(
        refused,
        TransportApplicationError::Boundary(BoundaryStageError::Session(
            BoundarySessionError::Evaluate(ProcessBoundaryError::ConsentRequired { .. })
        ))
    ));
    let click = independent_click_frame(delta, BASE_BPM_MILLI, 512, 128);
    let blocks = click / 256 + 2;
    let unchanged = run_blocks(engine, blocks, 256);
    expect_stereo_extent(&unchanged, blocks * 256);
    assert_eq!(click_positions(&unchanged), [] as [usize; 0]);
    let (receipts, groups) = collect_cycles(engine);
    assert!(receipts.iter().all(|r| r.correlation.is_none()));
    assert!(groups.is_empty(), "unexpected scheduled group: {groups:?}");
    let physical = drain(&app, &composition, processor, generation);
    expect_unchanged_callbacks::<256>(&physical, next, blocks);

    let exact = engine
        .control_apply_transport_scheduled(project, processor, &request(128))
        .expect("legal 128+128 requires no degraded consent");
    let recovery_head = next + u64::try_from(blocks * 256).unwrap();
    assert_eq!(exact.call_start.frame(), recovery_head);
    assert_eq!(exact.generation, generation);
    assert_eq!(exact.plan.precision, TimingPrecision::FrameAccurateEvents);
    assert_eq!(exact.plan.boundaries, [128]);
    assert!(
        exact.plan.degradations.is_empty(),
        "exact request degraded: {:?}",
        exact.plan.degradations
    );
    let recovered = run_blocks(engine, blocks, 256);
    expect_stereo_extent(&recovered, blocks * 256);
    assert_eq!(click_positions(&recovered), [click]);
    let physical = drain(&app, &composition, processor, generation);
    assert!(observed_window_matches(
        physical
            .into_iter()
            .map(|(s, n, p)| (s, n, p == ProcessOutcomeProvenance::Observed)),
        recovery_head,
        256,
        128,
    ));
    let (receipts, groups) = collect_cycles(engine);
    assert!(matches!(
        groups.as_slice(),
        [synvelis_player::dispatch::ScheduledControlObservation::Accepted { .. }]
    ));
    assert_group_receipts(&exact, &receipts, recovery_head, 128, 128);
    println!(
        "SV127_NO_CONSENT format={} W=256 refused=100 unchanged=256 exact=128 physical=128+128 generation={generation}",
        probe.format
    );
}

fn exercise_budget<const W: usize, const MAX: usize, const B: u32, const SPLIT: u32>(
    probe: &FixtureProbe,
    runner: &OsStr,
    range: CertifiedProcessRange,
    budget: u32,
) {
    let (app, c, processor, generation) = product::<W>(probe, runner, range, Some(budget));
    let e = c.engine();
    let project = app.workspace().session().project();
    let (at, len, _) = *drain(&app, &c, processor, generation)
        .last()
        .expect("report for the preceding callback");
    let next = at + u64::from(len);
    let delta = 288;
    let request = scheduled_request(8 * i64::from(PROJECT_PPQN) - delta, B);
    let result = e.control_apply_transport_scheduled(project, processor, &request);
    let click = independent_click_frame(delta, BASE_BPM_MILLI, MAX, SPLIT);
    let blocks = click / W + 2;
    let shift = SPLIT.checked_sub(B).unwrap();
    assert_eq!(2 * usize::try_from(SPLIT).unwrap(), W);
    let start = match (budget, result) {
        (
            n,
            Err(TransportApplicationError::Boundary(BoundaryStageError::Session(
                BoundarySessionError::Evaluate(ProcessBoundaryError::DeferralExceeded { boundary }),
            ))),
        ) if n + 1 == shift && boundary == B => {
            let report = run_blocks(e, blocks, W);
            expect_stereo_extent(&report, blocks * W);
            assert_eq!(click_positions(&report), [] as [usize; 0]);
            let (receipts, scheduled) = collect_cycles(e);
            assert!(
                receipts.iter().all(|r| r.correlation.is_none()),
                "rejected batch emitted correlated receipts: {receipts:?}"
            );
            assert!(
                scheduled.is_empty(),
                "partial scheduled work: {scheduled:?}"
            );
            let physical = drain(&app, &c, processor, generation);
            expect_unchanged_callbacks::<W>(&physical, next, blocks);
            next
        }
        (n, Ok(staged)) if n == shift => {
            assert_eq!(staged.generation, generation);
            assert_eq!(staged.call_start.frame(), next);
            assert_eq!(staged.plan.precision, TimingPrecision::DegradedWithConsent);
            assert_eq!(staged.plan.boundaries, [SPLIT]);
            assert!(
                matches!(staged.plan.degradations.as_slice(),[d] if d.requested==B&&d.applied==SPLIT)
            );
            let report = run_blocks(e, blocks, W);
            expect_stereo_extent(&report, blocks * W);
            let physical: Vec<_> = drain(&app, &c, processor, generation)
                .into_iter()
                .filter(|&(s, n, _)| {
                    s < next + u64::try_from(W).unwrap() && s + u64::from(n) > next
                })
                .collect();
            let (receipts, groups) = collect_cycles(e);
            assert_eq!(
                click_positions(&report),
                [click],
                "independent PCM at {next}, physical={physical:?}, groups={groups:?}, receipts={receipts:?}"
            );
            assert_eq!(
                physical,
                [
                    (next, SPLIT, ProcessOutcomeProvenance::Observed),
                    (
                        next + u64::from(SPLIT),
                        SPLIT,
                        ProcessOutcomeProvenance::Observed
                    )
                ]
            );
            assert!(
                matches!(
                    groups.as_slice(),
                    [synvelis_player::dispatch::ScheduledControlObservation::Accepted { .. }]
                ),
                "expected one atomic accepted group: {groups:?}"
            );
            assert_group_receipts(&staged, &receipts, next, u64::from(B), u64::from(SPLIT));
            next
        }
        (b, other) => panic!("unexpected budget {b} outcome {other:?}"),
    };
    reject_stale(&app, &c, processor, generation);
    println!(
        "SV127_CERTIFIED_RANGE format={} budget={budget} start={start} W={W} B={B} physical={} outcome={} pcm_frames_per_channel={} generation={generation} stale_rejected=true",
        probe.format,
        if budget < shift {
            W.to_string()
        } else {
            format!("{SPLIT}+{SPLIT}")
        },
        if budget < shift {
            "refused".to_owned()
        } else {
            format!("degraded_at_{SPLIT}")
        },
        blocks * W
    );
}

fn reject_stale(
    app: &SynvelisApp,
    c: &StatefulRoutingComposition,
    processor: ProcessorId,
    generation: u64,
) {
    let e = c.engine();
    let project = app.workspace().session().project();
    let endpoint = e
        .plugin_state_handles(generation)
        .into_iter()
        .find(|x| x.processor == processor)
        .unwrap();
    let mut changed = project.clone();
    let synvelis_project::ProcessorBinding::Resolved(ref mut plugin) = changed
        .routing
        .processors
        .get_mut(&processor)
        .unwrap()
        .binding
    else {
        panic!("resolved binding")
    };
    plugin.capability_revision += 1;
    assert!(matches!(
        c.restore_plugin_state_quiesced(generation, endpoint, &changed, vec![]),
        Err(ruviform_plugin_host::HostError::InvalidHandle)
    ));
    assert!(matches!(
        c.restore_plugin_state_quiesced(generation + 1, endpoint, project, vec![]),
        Err(ruviform_plugin_host::HostError::InvalidHandle)
    ));
}
