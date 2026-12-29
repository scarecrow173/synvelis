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

    fn drain(&mut self) -> synvelis_player::TickReport {
        self.dispatch.tick(
            self.controller.live(),
            BeatPoint::ZERO,
            MediaTime::new(300, frame_base()),
            active_generation(&self.engine),
        )
    }

    fn queue(&mut self, writes: &[FastControlWrite]) {
        for (index, write) in writes.iter().enumerate() {
            assert_eq!(
                self.dispatch
                    .fast_control(self.controller.live(), write.clone(), None),
                FastControlOutcome::Queued { depth: index + 1 }
            );
        }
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

    let full = fixture.drain();
    assert_eq!(
        (
            full.queue_delivered,
            full.queue_dropped,
            full.queue_retained
        ),
        (0, 0, 2)
    );
    assert_eq!(full.queue_revoked, []);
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

#[test]
fn successful_scan_with_unchanged_capabilities_delivers_the_accepted_write() {
    let mut fixture = ActiveSurface::new(1);
    let processor = fixture.processor;
    let write = fast_write(
        fixture.target,
        FIRST_FRAME,
        0.625,
        fixture.controller.live_revision(),
    );
    fixture.queue(std::slice::from_ref(&write));
    let Some(ParameterEnumerationStatus::Current(previous)) =
        fixture.dispatch.parameter_status(processor)
    else {
        panic!("fixture has no parameter authority");
    };
    let before = previous.generation();
    let current = fixture
        .dispatch
        .reenumerate_parameters(fixture.controller.live(), processor)
        .unwrap();
    assert!(
        matches!(current, ParameterEnumerationStatus::Current(snapshot) if snapshot.generation() == before)
    );
    let tick = fixture.drain();
    assert_eq!(
        (
            tick.queue_delivered,
            tick.queue_dropped,
            tick.queue_retained
        ),
        (1, 0, 0)
    );
    assert_eq!(tick.queue_revoked, []);
    fixture.run(24);
    let instances = fixture.instances.lock().unwrap();
    let events = instances[0].lock().unwrap();
    assert_eq!(
        events.as_slice(),
        [
            Delivered {
                abs_frame: 300,
                param_id: 7,
                value: 0.0
            }, // automation in the same batch
            Delivered {
                abs_frame: FIRST_FRAME.cast_unsigned(),
                param_id: 7,
                value: write.value,
            }
        ]
    );
}

#[test]
fn queued_lowering_failures_are_reported_with_the_original_write() {
    let mut fixture = ActiveSurface::new(3);
    let rev = fixture.controller.live_revision();
    let unbound = fast_write(ParameterTargetId::new(0xdead), FIRST_FRAME, 0.125, rev);
    let invalid = fast_write(fixture.target, SECOND_FRAME, f64::INFINITY, rev);
    let valid = fast_write(fixture.target, REJECT_FRAME, 0.375, rev);
    fixture.queue(&[unbound.clone(), invalid.clone(), valid]);
    let tick = fixture.drain();
    assert_eq!(
        (
            tick.queue_delivered,
            tick.queue_dropped,
            tick.queue_retained
        ),
        (1, 2, 0)
    );
    assert_eq!(tick.nodes_dispatched, 1);
    let [a, b] = tick.queue_revoked.as_slice() else {
        panic!("{tick:?}")
    };
    assert_eq!((a.generation, b.generation), (1, 1));
    assert_eq!((a.accepted_generation, b.accepted_generation), (1, 1));
    assert_eq!(a.reason, FastControlDiscardReason::UnboundTarget);
    assert!(matches!(
        b.reason,
        FastControlDiscardReason::Lowering(synvelis_project::Error::Validation(_))
    ));
    assert_eq!(a.write, unbound);
    assert_eq!(b.write, invalid);
    assert_eq!(fixture.dispatch.queue_depth(), 0);
    assert_eq!(fixture.drain().queue_revoked, []);
}

#[test]
fn atomic_dispatch_failure_rejects_every_queued_write_in_fifo_order() {
    let mut fixture = ActiveSurface::new(3);
    let rev = fixture.controller.live_revision();
    let valid = fast_write(fixture.target, FIRST_FRAME, 0.125, rev);
    let unbound = fast_write(ParameterTargetId::new(0xdead), SECOND_FRAME, 0.25, rev);
    let mut oversized = fast_write(fixture.target, REJECT_FRAME, 0.375, rev);
    oversized.position = MediaTime::new(i64::MAX, TimeBase::new(1, 1).unwrap());
    let writes = [valid, unbound, oversized];
    fixture.queue(&writes);
    let tick = fixture.drain();
    assert_eq!(tick.dispatch_errors, 1, "{tick:?}");
    assert_eq!((tick.nodes_dispatched, tick.events), (0, 0));
    assert_eq!(
        (
            tick.queue_delivered,
            tick.queue_dropped,
            tick.queue_retained
        ),
        (0, 3, 0)
    );
    assert_eq!(tick.queue_revoked.len(), writes.len());
    for (discard, write) in tick.queue_revoked.iter().zip(&writes) {
        assert_eq!(discard.accepted_generation, 1);
        assert_eq!(discard.generation, 1);
        assert_eq!(&discard.write, write);
    }
    assert_eq!(
        tick.queue_revoked[1].reason,
        FastControlDiscardReason::UnboundTarget
    );
    for index in [0, 2] {
        assert!(
            matches!(&tick.queue_revoked[index].reason, FastControlDiscardReason::Dispatch(error)
            if matches!(error.as_ref(), synvelis_player::BindingError::Dispatch(synvelis_player::DispatchError::PositionUnrepresentable)))
        );
    }
    assert_eq!(fixture.dispatch.queue_depth(), 0);
    let next = fixture.drain();
    assert_eq!(
        (
            next.queue_delivered,
            next.queue_dropped,
            next.queue_retained
        ),
        (0, 0, 0)
    );
    assert_eq!(next.queue_revoked, []);
    fixture.run(24);
    let instances = fixture.instances.lock().unwrap();
    let heard = instances[0].lock().unwrap();
    assert!(heard.iter().all(|event| {
        writes
            .iter()
            .all(|write| event.value.to_bits() != write.value.to_bits())
    }));
}
