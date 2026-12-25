use super::*;

const FIRST_FRAME: i64 = 4096;
const SECOND_FRAME: i64 = 4608;
const REJECT_FRAME: i64 = 4800;

struct ActiveSurface {
    controller: ProjectController,
    processor: ProcessorId,
    target: ParameterTargetId,
    engine: RoutingEngine,
    dispatch: RoutingControlDispatch,
    instances: InstanceLogs,
}

impl ActiveSurface {
    fn new(capacity: usize) -> Self {
        let root = scratch("active-retry-queue");
        let (mut controller, media, processor, _) = plugin_project(&root);
        let target = add_plugin_param(&mut controller, processor, "gain", 7);
        let revision = controller.live_revision();
        let (adapter, instances) = rec_host_with_scan(Some(Arc::new(AtomicBool::new(false))));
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
        let dispatch =
            RoutingControlDispatch::attach(&mut engine, 1, controller.live(), &catalog(processor))
                .unwrap()
                .with_queue_capacity(capacity);
        assert!(dispatch.binding(target).is_some());
        Self {
            controller,
            processor,
            target,
            engine,
            dispatch,
            instances,
        }
    }

    fn write(&mut self, frame: i64, value: f64) -> FastControlOutcome {
        self.dispatch.fast_control(
            self.controller.live(),
            fast_write(self.target, frame, value, self.controller.live_revision()),
            active_generation(&self.engine),
        )
    }

    // No intervening callback: the first non-Delivered result is the
    // real bounded node queue's refusal, not the inactive admission path.
    fn fill_node(&mut self, expected: FastControlOutcome) -> f64 {
        for index in 0..16_384u32 {
            let value = f64::from(index + 1) / 32_768.0;
            let prior = self.dispatch.last_plan(self.processor).cloned();
            let outcome = self.write(FIRST_FRAME, value);
            if outcome == FastControlOutcome::Delivered {
                continue;
            }
            let prior = prior.expect("node must accept some writes before saturation");
            assert!(Arc::ptr_eq(
                self.dispatch.last_plan(self.processor).unwrap(),
                &prior
            ));
            assert_eq!(
                outcome, expected,
                "active node retries must respect the configured queue limit"
            );
            return value;
        }
        panic!("actual node command queue never filled");
    }

    fn run(&mut self, blocks: usize) {
        self.engine.run(blocks, PumpPolicy::Every(1)).unwrap();
    }
}

#[test]
fn active_node_queue_full_respects_zero_retry_capacity() {
    let mut fixture = ActiveSurface::new(0);
    let rejected = fixture.fill_node(FastControlOutcome::Blocked(FastControlBlockKind::QueueFull));
    assert_eq!(fixture.dispatch.queue_depth(), 0);
    fixture.run(24);
    let instances = fixture.instances.lock().unwrap();
    let delivered = instances[0].lock().unwrap();
    assert!(
        delivered
            .iter()
            .all(|event| event.value.to_bits() != rejected.to_bits())
    );
}

#[test]
fn active_node_queue_full_preserves_accepted_retries_and_rejects_new_write() {
    let mut fixture = ActiveSurface::new(2);
    let first = fixture.fill_node(FastControlOutcome::Queued { depth: 1 });
    assert_eq!(
        fixture.write(SECOND_FRAME, 0.75),
        FastControlOutcome::Queued { depth: 2 }
    );
    let prior = Arc::clone(fixture.dispatch.last_plan(fixture.processor).unwrap());
    assert_eq!(
        fixture.write(REJECT_FRAME, 0.875),
        FastControlOutcome::Blocked(FastControlBlockKind::QueueFull),
        "active node retries must respect the configured queue limit"
    );
    assert_eq!(fixture.dispatch.queue_depth(), 2);
    assert!(Arc::ptr_eq(
        fixture.dispatch.last_plan(fixture.processor).unwrap(),
        &prior
    ));

    // Advance real callbacks before retrying; both admitted intents
    // survive saturation and the rejected value never gets staged.
    fixture.run(2);
    let report = fixture.dispatch.tick(
        fixture.controller.live(),
        BeatPoint::ZERO,
        MediaTime::new(768, frame_base()),
        active_generation(&fixture.engine),
    );
    assert_eq!(report.queue_delivered, 2);
    assert_eq!(report.queue_retained, 0);
    assert_eq!(report.queue_dropped, 0);
    assert_eq!(fixture.dispatch.queue_depth(), 0);
    fixture.run(24);
    let instances = fixture.instances.lock().unwrap();
    let delivered = instances[0].lock().unwrap();
    for (frame, value) in [(FIRST_FRAME, first), (SECOND_FRAME, 0.75)] {
        let observed: Vec<_> = delivered
            .iter()
            .filter(|event| event.value.to_bits() == value.to_bits())
            .collect();
        assert_eq!(observed.len(), 1, "admitted retry must deliver once");
        assert_eq!(observed[0].abs_frame, u64::try_from(frame).unwrap());
        assert_eq!(observed[0].param_id, 7);
    }
    assert!(
        delivered
            .iter()
            .all(|event| event.value.to_bits() != 0.875_f64.to_bits())
    );
}
