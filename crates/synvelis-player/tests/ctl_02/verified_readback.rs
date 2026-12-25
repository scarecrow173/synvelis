//! Real RF hosted test instance and actual process/report/notice drains.
//! This is L0 fixture evidence, not a real VST3/CLAP ABI certification.
use super::*;
use synvelis_player::{
    host::PluginReportDrain,
    routing_control::{CurrentPluginReadback, PluginReadbackBlock},
};

struct ReadbackFixture {
    controller: ProjectController,
    media: PathBuf,
    processor: ProcessorId,
    target: ParameterTargetId,
    engine: RoutingEngine,
    dispatch: RoutingControlDispatch,
    drain: PluginReportDrain,
    fail_scan: Arc<AtomicBool>,
    announce: Arc<AtomicBool>,
    malformed: Arc<AtomicBool>,
    instances: InstanceLogs,
    generation: u64,
}

impl ReadbackFixture {
    fn new(name: &str, startup_report: bool) -> Self {
        let root = scratch(name);
        let (mut controller, media, processor, _) = plugin_project(&root);
        let target = add_plugin_param(&mut controller, processor, "gain", 7);
        let revision = controller.live_revision();
        let fail_scan = Arc::new(AtomicBool::new(false));
        let announce = Arc::new(AtomicBool::new(startup_report));
        let malformed = Arc::new(AtomicBool::new(false));
        let (adapter, instances) = rec_host_with_report_fixture(
            Some(Arc::clone(&fail_scan)),
            0.5,
            Some(Arc::clone(&announce)),
            Some(Arc::clone(&malformed)),
        );
        let drain = adapter.report_drain();
        let mut engine = new_engine();
        engine.set_processor_host(Box::new(adapter));
        let prepared = engine
            .prepare(
                &request(1, revision),
                controller.live(),
                revision,
                deps_default(controller.live(), &media),
            )
            .unwrap()
            .expect_built();
        engine
            .publish(prepared, controller.live(), revision)
            .unwrap();
        engine.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(active_generation(&engine), Some(1));
        let mut dispatch =
            RoutingControlDispatch::attach(&mut engine, 1, controller.live(), &catalog(processor))
                .unwrap();
        assert!(dispatch.binding(target).is_some());
        assert_eq!(
            dispatch.current_plugin_readback(
                controller.live(),
                revision,
                target,
                active_generation(&engine),
            ),
            Err(PluginReadbackBlock::NotRequested)
        );
        dispatch
            .request_plugin_readback(
                controller.live(),
                revision,
                target,
                active_generation(&engine),
            )
            .unwrap();
        Self {
            controller,
            media,
            processor,
            target,
            engine,
            dispatch,
            drain,
            fail_scan,
            announce,
            malformed,
            instances,
            generation: 1,
        }
    }

    fn readback(&mut self) -> Result<CurrentPluginReadback, PluginReadbackBlock> {
        self.dispatch.current_plugin_readback(
            self.controller.live(),
            self.controller.live_revision(),
            self.target,
            active_generation(&self.engine),
        )
    }

    fn output(&mut self) -> ReportDrainReport {
        self.drain.drain(
            &mut self.dispatch,
            &self.engine.plugin_state_handles(self.generation),
            self.generation,
            active_generation(&self.engine),
        )
    }

    fn notices(&mut self) {
        let report = self.drain.drain_param_notices(
            &mut self.dispatch,
            &self.engine.plugin_state_handles(self.generation),
            self.generation,
            active_generation(&self.engine),
            self.controller.live(),
        );
        assert!(report.attached && !report.generation_gated && !report.inactive_gated);
        assert_eq!(report.drained, 1);
        assert_eq!(report.errors, [] as [(ProcessorId, HostError); 0]);
    }

    fn qualify(&mut self) {
        assert_eq!(self.output().events, 0);
        assert_eq!(
            self.readback(),
            Err(PluginReadbackBlock::AwaitingEmptyBoundary)
        );
        self.notices();
        assert_eq!(self.readback(), Err(PluginReadbackBlock::NoCurrentReport));
    }

    fn write(&mut self, frame: i64, value: f64) {
        assert_eq!(
            self.dispatch.fast_control(
                self.controller.live(),
                fast_write(self.target, frame, value, self.controller.live_revision()),
                active_generation(&self.engine),
            ),
            FastControlOutcome::Delivered,
        );
        self.engine.run(2, PumpPolicy::Every(1)).unwrap();
    }

    fn final_report(&mut self, value: f64) {
        let report = self.output();
        assert_eq!(report.reported, 1);
        assert_eq!(self.readback(), Err(PluginReadbackBlock::AwaitingNotice));
        self.notices();
        let actual = self.readback().unwrap();
        assert_eq!(actual.value().to_bits(), value.to_bits());
        assert_eq!(actual.target(), self.target);
        assert_eq!(actual.revision(), self.controller.live_revision());
        assert_eq!(actual.graph_generation(), self.generation);
        assert_eq!(actual.capability_generation().get(), 1);
    }

    fn fresh_generation(&mut self) {
        let revision = self.controller.live_revision();
        let prepared = self
            .engine
            .prepare(
                &request(2, revision),
                self.controller.live(),
                revision,
                deps_default(self.controller.live(), &self.media),
            )
            .unwrap()
            .expect_built();
        self.engine
            .publish(prepared, self.controller.live(), revision)
            .unwrap();
        self.engine.run(1, PumpPolicy::Every(1)).unwrap();
        self.generation = 2;
        assert_eq!(active_generation(&self.engine), Some(2));
        self.dispatch
            .sync(
                &mut self.engine,
                2,
                self.controller.live(),
                &catalog(self.processor),
            )
            .unwrap();
        assert_eq!(self.readback(), Err(PluginReadbackBlock::NotRequested));
        self.dispatch
            .request_plugin_readback(
                self.controller.live(),
                revision,
                self.target,
                active_generation(&self.engine),
            )
            .unwrap();
    }
}

#[test]
fn actual_initial_readback_requires_empty_then_notice_then_real_report_and_no_pending_revokes() {
    let mut f = ReadbackFixture::new("real-readback", true);
    assert_eq!(
        f.readback(),
        Err(PluginReadbackBlock::AwaitingEmptyBoundary)
    );
    let startup = f.output();
    assert_eq!(startup.param_reports, 1);
    assert_eq!(startup.reported, 0);
    assert_eq!(startup.no_pending, 1);
    f.notices();
    assert_eq!(
        f.readback(),
        Err(PluginReadbackBlock::AwaitingEmptyBoundary)
    );
    f.qualify();
    f.write(300, 0.8);
    assert_eq!(
        f.instances.lock().unwrap()[0].lock().unwrap()[0]
            .value
            .to_bits(),
        0.8_f64.to_bits()
    );
    f.final_report(0.4); // actual fixture returns half, never host 0.8
    assert_eq!(f.readback().unwrap().value().to_bits(), 0.4_f64.to_bits());
    assert_eq!(
        f.dispatch.current_plugin_readback(
            f.controller.live(),
            f.controller.live_revision(),
            f.target,
            None,
        ),
        Err(PluginReadbackBlock::InactiveGeneration)
    );
    assert_eq!(
        f.dispatch.current_plugin_readback(
            f.controller.live(),
            ProjectRevision(f.controller.live_revision().0 + 1),
            f.target,
            active_generation(&f.engine),
        ),
        Err(PluginReadbackBlock::StaleSurface)
    );

    // Independent actual output with no eligible ledger entry is not the
    // old confirmed report, nor a new accepted delivery report.
    f.announce.store(true, Ordering::Relaxed);
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let independent = f.output();
    assert_eq!(independent.param_reports, 1);
    assert_eq!(independent.no_pending, 1);
    assert_eq!(independent.reported, 0);
    f.notices();
    assert_eq!(f.readback(), Err(PluginReadbackBlock::NoCurrentReport));

    // A current raw malformed report remains legacy observable but cannot
    // be used by this finite readback as an actual current reference.
    f.malformed.store(true, Ordering::Relaxed);
    f.write(1100, 0.6);
    let malformed = f.output();
    assert_eq!(malformed.reported, 1);
    f.notices();
    assert_eq!(f.readback(), Err(PluginReadbackBlock::NoCurrentReport));
}

#[test]
fn actual_rescan_before_confirmation_retires_same_handle_and_new_generation_requalifies() {
    let mut f = ReadbackFixture::new("readback-rescan", false);
    f.qualify();
    f.write(300, 0.6);
    assert_eq!(f.output().reported, 1);
    assert_eq!(f.readback(), Err(PluginReadbackBlock::AwaitingNotice));
    // The actual endpoint's structural notice precedes readback confirm.
    f.fail_scan.store(true, Ordering::Relaxed);
    f.notices();
    assert!(matches!(
        f.readback(),
        Err(PluginReadbackBlock::ChangedBinding | PluginReadbackBlock::RetiredSource)
    ));
    f.fail_scan.store(false, Ordering::Relaxed);
    let status = f
        .dispatch
        .reenumerate_parameters(f.controller.live(), f.processor)
        .unwrap();
    let ParameterEnumerationStatus::Current(snapshot) = status else {
        panic!("real rescan did not publish");
    };
    assert!(snapshot.generation().get() > 1);
    assert_eq!(f.readback(), Err(PluginReadbackBlock::RetiredSource));
    // The old semantic binding stays defunct under the existing CTL-02
    // contract. Readback retirement must not re-admit its delivery.
    assert!(f.dispatch.binding(f.target).is_none());
    assert_eq!(
        f.dispatch.fast_control(
            f.controller.live(),
            fast_write(f.target, 900, 0.8, f.controller.live_revision()),
            active_generation(&f.engine),
        ),
        FastControlOutcome::Blocked(FastControlBlockKind::Lowering)
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert_eq!(f.instances.lock().unwrap()[0].lock().unwrap().len(), 1);
    assert_eq!(f.output().reported, 0);
    f.notices();
    assert_eq!(f.readback(), Err(PluginReadbackBlock::RetiredSource));

    // Real production connection creates a distinct host handle for the
    // new graph. Its first publication and empty boundary are independent.
    let old = f.engine.plugin_state_handles(1)[0].handle;
    f.fresh_generation();
    let new = f.engine.plugin_state_handles(2)[0].handle;
    assert_ne!(old, new);
    assert_eq!(
        f.readback(),
        Err(PluginReadbackBlock::AwaitingEmptyBoundary)
    );
    f.qualify();
    f.write(300, 0.5);
    f.final_report(0.25);
    assert_eq!(f.instances.lock().unwrap().len(), 2);
}

#[test]
fn foreign_real_host_and_public_generic_drain_cannot_qualify_readback() {
    let mut f = ReadbackFixture::new("readback-host-a", false);
    let foreign = ReadbackFixture::new("readback-host-b", false);
    f.qualify();
    f.write(300, 0.8);
    f.final_report(0.4);
    // Different actual host cell cannot authorize this graph's report,
    // even if process-local handle numbers happen to coincide.
    let _ = foreign.drain.drain(
        &mut f.dispatch,
        &f.engine.plugin_state_handles(1),
        1,
        active_generation(&f.engine),
    );
    assert_eq!(f.readback(), Err(PluginReadbackBlock::RetiredSource));

    let mut f = ReadbackFixture::new("readback-generic", false);
    f.qualify();
    f.write(300, 0.8);
    // Existing generic ledger seam is still useful for its legacy tests,
    // but its injected value is not independently qualified actual data.
    let report = f.dispatch.drain_output_reports(
        &f.engine.plugin_state_handles(1),
        1,
        active_generation(&f.engine),
        |_handle, out| {
            out.push(Event::new(
                0,
                EventKind::ParamValue(ParamEvent {
                    param_id: ParamId(7),
                    value: ParamValue::new(0.5).unwrap(),
                }),
            ));
            Ok(ReportDrain::Drained)
        },
    );
    assert_eq!(report.reported, 1);
    f.notices();
    assert_eq!(f.readback(), Err(PluginReadbackBlock::RetiredSource));
}
