//! Observe one approved input through the production App cadence and actual
//! routing bridge. The two injected subscriptions do not open OS ports.
use super::*;
use ruviform_audio_core::device::{DeviceError, DeviceResult};
use ruviform_audio_core::midi_input::{MidiLiveInput, MidiReadStats};
use ruviform_media_core::{MidiLive1, MidiSync1, TimedMidiLive1};
use std::cell::RefCell;
use std::collections::VecDeque;
use synvelis_app::external_clock::{ClockGap, ClockStatus, ExternalClockError};

const SELECTED: &str = "selected-virtual-clock";
const OTHER: &str = "other-virtual-clock";

#[derive(Default)]
struct FullInputState {
    events: VecDeque<TimedMidiLive1>,
    reads: usize,
    dropped: u64,
    fault: Option<DeviceError>,
}

#[derive(Clone, Default)]
struct FullInput(Rc<RefCell<FullInputState>>);

impl MidiLiveInput for FullInput {
    fn read(
        &mut self,
        out: &mut Vec<TimedMidiLive1>,
        max_events: usize,
    ) -> DeviceResult<MidiReadStats> {
        let mut state = self.0.borrow_mut();
        state.reads += 1;
        if let Some(fault) = state.fault.take() {
            return Err(fault);
        }
        let count = max_events.min(state.events.len());
        out.extend(state.events.drain(..count));
        Ok(MidiReadStats::new(std::mem::take(&mut state.dropped)))
    }

    fn close(&mut self) {}
}

fn full_fixture() -> (Fixture, FullInput, FullInput) {
    let selected = FullInput::default();
    let other = FullInput::default();
    let fx = fixture_with(anchor(), |instrument, plain| {
        let subscription = |input: FullInput, id: &str| {
            LiveMidiInput::with_clock_port(
                Box::new(input),
                id.into(),
                InputConfig::new(8),
                anchor(),
            )
        };
        BTreeMap::from([
            (instrument, subscription(selected.clone(), SELECTED)),
            (plain, subscription(other.clone(), OTHER)),
        ])
    });
    (fx, selected, other)
}

fn live(frame: u64, event: MidiLive1) -> TimedMidiLive1 {
    TimedMidiLive1 {
        stamp: timed(frame, note_on(60)).stamp,
        event,
    }
}

fn sync(frame: u64, event: MidiSync1) -> TimedMidiLive1 {
    live(frame, MidiLive1::Sync(event))
}

fn status(fx: &mut Fixture) -> ClockStatus {
    // A caller timestamp supplies no time/epoch authority once routed.
    fx.app
        .external_clock_status(EngineFrame::new(ClockEpochId::new(99), 0))
}

fn assert_unapproved_clock_preserves_voice(
    fx: &mut Fixture,
    selected: &FullInput,
    other: &FullInput,
) {
    selected.0.borrow_mut().events.extend([
        sync(0, MidiSync1::Clock),
        live(288, MidiLive1::Voice(note_on(60))),
        live(416, MidiLive1::Voice(note_off(60))),
    ]);
    fx.engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        selected.0.borrow().reads,
        0,
        "callback never reads this port"
    );
    fx.app.ui_pump();
    assert_eq!(selected.0.borrow().reads, 1);
    assert_eq!(other.0.borrow().reads, 1);
    assert_eq!(status(fx), ClockStatus::Unbound);
    fx.engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        delivered(&fx.instances, 0),
        [
            Rec {
                frame_offset: 32,
                event: note_on(60)
            },
            Rec {
                frame_offset: 160,
                event: note_off(60)
            }
        ],
        "ordinary note order and stamped offsets survive the same full read"
    );
}

#[test]
fn single_read_scoped_and_candidate_only() {
    let (mut fx, selected, other) = full_fixture();
    let before = fx.app.workspace().session().project().clone();
    let transport = fx.app.workspace().session().transport().clone();
    let rev = fx.app.workspace().session().revision();
    assert!(matches!(
        fx.app
            .approve_routed_external_clock(fx.instrument, SELECTED),
        Err(ExternalClockError::InvalidSelection)
    ));

    assert_unapproved_clock_preserves_voice(&mut fx, &selected, &other);

    assert!(matches!(
        fx.app.approve_routed_external_clock(fx.instrument, OTHER),
        Err(ExternalClockError::InvalidSelection)
    ));
    fx.app
        .approve_routed_external_clock(fx.instrument, SELECTED)
        .unwrap();
    assert_eq!(
        fx.app.observe_external_clock(
            SELECTED,
            &[sync(0, MidiSync1::Clock), sync(1, MidiSync1::Clock)],
            MidiReadStats::new(0),
            EngineFrame::new(ClockEpochId::new(0), 512),
        ),
        ClockStatus::Pending { intervals: 0 },
        "a separate manual read cannot feed a composed route"
    );

    fx.engine.run(88, PumpPolicy::Every(1)).unwrap();
    selected.0.borrow_mut().events.extend(
        std::iter::once(sync(0, MidiSync1::Start))
            .chain((0..24).map(|n| sync(n * 1_000, MidiSync1::Clock))),
    );
    other
        .0
        .borrow_mut()
        .events
        .push_back(sync(0, MidiSync1::Stop));
    other.0.borrow_mut().dropped = 1;
    fx.app.ui_pump();
    assert_eq!(selected.0.borrow().reads, 2);
    assert_eq!(other.0.borrow().reads, 2);
    assert_eq!(status(&mut fx), ClockStatus::Pending { intervals: 23 });
    let observed = fx.app.routed_external_clock_frame().unwrap();
    assert_eq!(observed.frame(), 23_040);
    assert!(matches!(
        fx.app.preview_external_tempo(960, observed),
        Err(ExternalClockError::NotStable)
    ));

    fx.engine.run(4, PumpPolicy::Every(1)).unwrap();
    selected.0.borrow_mut().events.extend([
        sync(24_000, MidiSync1::Clock),
        sync(24_001, MidiSync1::Stop),
    ]);
    fx.app.ui_pump();
    assert_eq!(selected.0.borrow().reads, 3);
    assert_eq!(other.0.borrow().reads, 3);
    let ClockStatus::Stable(estimate) = status(&mut fx) else {
        panic!("only the selected 25-pulse input stabilizes");
    };
    assert_eq!(estimate.port_id.as_ref(), SELECTED);
    assert_eq!(estimate.as_of_frame, 24_000);
    assert_eq!(estimate.interval_twice, 2_000);
    assert_eq!(estimate.bpm_milli(), Some(120_000));
    assert_eq!(estimate.phase_mod24, None);
    assert_eq!(fx.app.workspace().session().project(), &before);
    assert_eq!(fx.app.workspace().session().revision(), rev);
    assert_eq!(fx.app.workspace().session().transport(), &transport);

    let now = fx.app.routed_external_clock_frame().unwrap();
    let preview = fx.app.preview_external_tempo(960, now).unwrap();
    assert_eq!(
        fx.app.confirm_external_tempo(&preview, now).unwrap().0,
        rev.0 + 1
    );
    assert!(
        fx.app
            .workspace()
            .session()
            .project()
            .tempo_map
            .tempo_events
            .iter()
            .any(|event| event.tick == 960 && event.bpm_milli == 120_000)
    );
    assert!(fx.app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(fx.app.workspace().session().project(), &before);
    assert_eq!(fx.app.workspace().session().transport(), &transport);
}

#[test]
fn disconnect_and_actual_clock_timeout_revoke_old_receipts() {
    let (mut fx, selected, _) = full_fixture();
    fx.engine.run(94, PumpPolicy::Every(1)).unwrap();
    fx.app
        .approve_routed_external_clock(fx.instrument, SELECTED)
        .unwrap();
    let fill = || {
        selected
            .0
            .borrow_mut()
            .events
            .extend((0..=24).map(|n| sync(n * 1_000, MidiSync1::Clock)));
    };
    fill();
    fx.app.ui_pump();
    let now = fx.app.routed_external_clock_frame().unwrap();
    let first = fx.app.preview_external_tempo(960, now).unwrap();

    selected.0.borrow_mut().fault = Some(DeviceError::StreamInvalidated);
    fx.app.ui_pump();
    assert_eq!(status(&mut fx), ClockStatus::Unbound);
    assert!(matches!(
        fx.app.confirm_external_tempo(&first, now),
        Err(ExternalClockError::StaleCandidate)
    ));
    fill();
    fx.app.ui_pump();
    assert_eq!(
        status(&mut fx),
        ClockStatus::Unbound,
        "resumed data needs new consent"
    );

    fx.app
        .approve_routed_external_clock(fx.instrument, SELECTED)
        .unwrap();
    fill();
    fx.app.ui_pump();
    let second = fx.app.preview_external_tempo(960, now).unwrap();
    assert!(matches!(
        fx.app.confirm_external_tempo(&first, now),
        Err(ExternalClockError::StaleCandidate)
    ));
    fx.engine.run(12, PumpPolicy::Every(1)).unwrap();
    fx.app.ui_pump();
    assert_eq!(
        status(&mut fx),
        ClockStatus::Discontinuous(ClockGap::Timeout)
    );
    assert!(matches!(
        fx.app.confirm_external_tempo(&second, now),
        Err(ExternalClockError::StaleCandidate)
    ));
}
