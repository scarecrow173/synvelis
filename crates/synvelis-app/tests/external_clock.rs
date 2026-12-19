//! Synthetic stamped MIDI at the same app entrypoint used by a caller
//! supplying a live RF subscription. No sound device, MIDI port, or OS GUI.

use ruviform_audio_core::midi_input::MidiReadStats;
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, InputStamp, MapRejection, MidiLive1,
    MidiSync1, TimeBase, TimedMidiLive1, TimestampProvenance,
};
use ruviform_ui::BackendReport;
use synvelis_app::{
    SynvelisApp,
    external_clock::{ClockGap, ClockStatus, ExternalClockError},
};
use synvelis_project::{InMemoryStore, ProjectOp};

const PORT: &str = "selected-test-port";
const RATE: u32 = 48_000;

fn now(epoch: u64, frame: u64) -> EngineFrame {
    EngineFrame::new(ClockEpochId::new(epoch), frame)
}

fn stamp(frame: u64, event: MidiSync1) -> TimedMidiLive1 {
    TimedMidiLive1 {
        stamp: InputStamp {
            ticks: frame,
            base: TimeBase::sample_rate(RATE).unwrap(),
            domain: ClockDomainId::MONOTONIC,
            provenance: TimestampProvenance::Carried,
        },
        event: MidiLive1::Sync(event),
    }
}

fn approve(app: &mut SynvelisApp, epoch: u64) {
    app.approve_external_clock(
        PORT,
        ClockAnchor {
            domain: ClockDomainId::MONOTONIC,
            stamp_ticks: 0,
            stamp_base: TimeBase::sample_rate(RATE).unwrap(),
            frame: now(epoch, 0),
            calibration: TimestampProvenance::Carried,
        },
        RATE,
    )
    .unwrap();
}

fn app() -> SynvelisApp {
    let mut app = SynvelisApp::new(BackendReport::available("headless-clock", "1".into()));
    approve(&mut app, 1);
    app
}

fn feed(app: &mut SynvelisApp, pulses: impl IntoIterator<Item = u64>) -> ClockStatus {
    let batch: Vec<_> = pulses
        .into_iter()
        .map(|t| stamp(t, MidiSync1::Clock))
        .collect();
    let last = batch.last().unwrap().stamp.ticks;
    app.observe_external_clock(PORT, &batch, MidiReadStats::new(0), now(1, last))
}

#[test]
fn pending_at_twenty_four_pulses_and_exact_at_twenty_five() {
    let mut app = app();
    let before = app.workspace().session().project().clone();
    let rev = app.workspace().session().revision();
    assert_eq!(
        feed(&mut app, (0..24).map(|n| n * 1000)),
        ClockStatus::Pending { intervals: 23 },
    );
    assert!(matches!(
        app.preview_external_tempo(0, now(1, 23_000)),
        Err(ExternalClockError::NotStable)
    ));
    let ClockStatus::Stable(estimate) = feed(&mut app, [24_000]) else {
        panic!("25th pulse must finish the averaging window")
    };
    assert_eq!(estimate.port_id.as_ref(), PORT);
    assert_eq!(estimate.clock_domain, ClockDomainId::MONOTONIC);
    assert_eq!(estimate.epoch, ClockEpochId::new(1));
    assert_eq!(estimate.as_of_frame, 24_000);
    assert_eq!(estimate.interval_twice, 2000);
    assert_eq!(estimate.bpm_milli(), Some(120_000));
    assert_eq!(estimate.phase_mod24, None);
    assert_eq!(app.workspace().session().project(), &before);
    assert_eq!(app.workspace().session().revision(), rev);
}

#[test]
fn even_median_is_a_rational_not_a_rounded_interval() {
    let mut app = app();
    // 12 x 999 and 12 x 1000 frames: median = 999.5 frames.
    let trace = std::iter::once(0).chain([999; 12].into_iter().chain([1000; 12]).scan(
        0,
        |frame, dt| {
            *frame += dt;
            Some(*frame)
        },
    ));
    let ClockStatus::Stable(estimate) = feed(&mut app, trace) else {
        panic!("stable half-frame median")
    };
    assert_eq!(estimate.interval_twice, 1_999);
    assert_eq!(estimate.bpm_milli(), Some(120_060));
}

#[test]
fn dropout_timeout_and_foreign_port_revoke_old_review() {
    let mut app = app();
    let before = app.workspace().session().project().clone();
    feed(&mut app, (0..=24).map(|n| n * 1000));
    let old = app.preview_external_tempo(960, now(1, 24_000)).unwrap();
    assert_eq!(
        feed(&mut app, [26_000]),
        ClockStatus::Discontinuous(ClockGap::IntervalOutlier)
    );
    assert!(matches!(
        app.confirm_external_tempo(&old, now(1, 26_000)),
        Err(ExternalClockError::StaleCandidate)
    ));
    assert!(matches!(
        feed(&mut app, (27..=50).map(|n| n * 1000)),
        ClockStatus::Stable(_)
    ));
    assert!(matches!(
        app.external_clock_status(now(1, 52_999)),
        ClockStatus::Stable(_)
    ));
    let second = app.preview_external_tempo(960, now(1, 52_999)).unwrap();
    assert_eq!(
        app.external_clock_status(now(1, 53_000)),
        ClockStatus::Discontinuous(ClockGap::Timeout)
    );
    assert!(matches!(
        app.confirm_external_tempo(&second, now(1, 53_000)),
        Err(ExternalClockError::StaleCandidate)
    ));
    feed(&mut app, (54..=78).map(|n| n * 1000));
    assert_eq!(
        app.observe_external_clock(
            "other-port",
            &[stamp(79_000, MidiSync1::Clock)],
            MidiReadStats::new(0),
            now(1, 79_000),
        ),
        ClockStatus::Discontinuous(ClockGap::WrongPort)
    );
    assert_eq!(app.workspace().session().project(), &before);
}

#[test]
fn wrong_epoch_late_duplicate_and_unknown_units_fail_closed() {
    let mut app = app();
    let mut missing_unit = stamp(0, MidiSync1::Clock);
    missing_unit.stamp.base = TimeBase::new(1, 1_000).unwrap();
    assert_eq!(
        app.observe_external_clock(PORT, &[missing_unit], MidiReadStats::new(0), now(1, 0)),
        ClockStatus::Discontinuous(ClockGap::Mapping(MapRejection::BaseMismatch))
    );
    missing_unit.stamp.provenance = TimestampProvenance::Estimated;
    assert_eq!(
        app.observe_external_clock(PORT, &[missing_unit], MidiReadStats::new(0), now(1, 0)),
        ClockStatus::Discontinuous(ClockGap::UntrustedTimestamp)
    );
    assert_eq!(
        feed(&mut app, [1_000, 1_000]),
        ClockStatus::Discontinuous(ClockGap::NonMonotonic)
    );
    assert!(matches!(
        feed(&mut app, (2..=26).map(|n| n * 1000)),
        ClockStatus::Stable(_)
    ));
    let old = app.preview_external_tempo(960, now(1, 26_000)).unwrap();
    assert_eq!(
        app.external_clock_status(now(2, 0)),
        ClockStatus::Discontinuous(ClockGap::EpochChanged)
    );
    assert_eq!(
        feed(&mut app, [27_000]),
        ClockStatus::Discontinuous(ClockGap::EpochChanged)
    );
    approve(&mut app, 2);
    let next: Vec<_> = (0..=24)
        .map(|n| stamp(n * 1000, MidiSync1::Clock))
        .collect();
    assert!(matches!(
        app.observe_external_clock(PORT, &next, MidiReadStats::new(0), now(2, 24_000)),
        ClockStatus::Stable(_)
    ));
    assert!(matches!(
        app.confirm_external_tempo(&old, now(2, 24_000)),
        Err(ExternalClockError::StaleCandidate)
    ));
    assert_eq!(
        app.observe_external_clock(PORT, &[], MidiReadStats::new(1), now(2, 25_000)),
        ClockStatus::Discontinuous(ClockGap::BackendDrop)
    );
}

#[test]
fn midi_start_stop_never_move_transport_adoption_is_one_normal_undo() {
    let mut app = app();
    let before = app.workspace().session().project().clone();
    let transport = app.workspace().session().transport().clone();
    let rev = app.workspace().session().revision();
    app.observe_external_clock(
        PORT,
        &[stamp(0, MidiSync1::Start)],
        MidiReadStats::new(0),
        now(1, 0),
    );
    assert_eq!(app.workspace().session().transport(), &transport);
    assert_eq!(app.workspace().session().revision(), rev);
    let ClockStatus::Stable(estimate) = feed(&mut app, (0..=24).map(|n| n * 750)) else {
        panic!("stable 160 BPM")
    };
    assert_eq!(estimate.phase_mod24, Some(0));
    assert_eq!(estimate.bpm_milli(), Some(160_000));
    app.transport_set(true);
    let ClockStatus::Stable(stopped) = app.observe_external_clock(
        PORT,
        &[stamp(18_000, MidiSync1::Stop)],
        MidiReadStats::new(0),
        now(1, 18_000),
    ) else {
        panic!("Stop changes only phase authority")
    };
    assert_eq!(stopped.phase_mod24, None);
    assert!(app.workspace().session().transport().playing);
    assert_eq!(app.workspace().session().revision(), rev);
    app.transport_set(false);
    let preview = app.preview_external_tempo(0, now(1, 18_000)).unwrap();
    assert_eq!(preview.target_tick(), 0);
    assert_eq!(preview.bpm_milli(), 160_000);
    assert_eq!(app.workspace().session().project(), &before);
    assert_eq!(app.workspace().session().transport(), &transport);
    assert_eq!(app.workspace().session().revision(), rev);
    let applied = app
        .confirm_external_tempo(&preview, now(1, 18_000))
        .unwrap();
    assert_eq!(applied.0, rev.0 + 1);
    let current = &app.workspace().session().project().tempo_map;
    assert_eq!(
        current.tempo_events.len(),
        before.tempo_map.tempo_events.len()
    );
    assert_eq!(current.tempo_events[0].bpm_milli, 160_000);
    assert_eq!(current.signature_events, before.tempo_map.signature_events);
    assert!(matches!(
        app.confirm_external_tempo(&preview, now(1, 18_000)),
        Err(ExternalClockError::StaleCandidate)
    ));
    assert!(app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(
        app.workspace().session().project().tempo_map,
        before.tempo_map
    );
    assert_eq!(app.workspace().session().transport(), &transport);
    assert!(!app.workspace_mut().session_mut().undo().unwrap());
}

#[test]
fn project_revision_cas_and_active_transport_refuse_external_adoption() {
    let mut app = app();
    feed(&mut app, (0..=24).map(|n| n * 1_000));
    let preview = app.preview_external_tempo(960, now(1, 24_000)).unwrap();
    app.transport_set(true);
    assert!(matches!(
        app.confirm_external_tempo(&preview, now(1, 24_000)),
        Err(ExternalClockError::SessionBusy)
    ));
    assert!(app.workspace().session().transport().playing);
    app.transport_set(false);
    let rev = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "revision has moved".into(),
            },
            rev,
        )
        .unwrap();
    assert!(matches!(
        app.confirm_external_tempo(&preview, now(1, 24_000)),
        Err(ExternalClockError::StaleCandidate)
    ));
    assert_eq!(
        app.workspace()
            .session()
            .project()
            .tempo_map
            .tempo_events
            .len(),
        1
    );
}

#[test]
fn accepts_exact_tolerance_boundaries_and_rejects_one_frame_beyond() {
    let mut app = app();
    feed(&mut app, (0..=24).map(|n| n * 1000));
    assert!(matches!(feed(&mut app, [25_100]), ClockStatus::Stable(_)));
    assert!(matches!(feed(&mut app, [26_000]), ClockStatus::Stable(_)));
    assert_eq!(
        feed(&mut app, [27_101]),
        ClockStatus::Discontinuous(ClockGap::IntervalOutlier)
    );
}

#[test]
fn rf_calibration_maps_native_millisecond_stamps_before_estimation() {
    let mut app = app();
    let milliseconds = TimeBase::new(1, 1000).unwrap();
    app.approve_external_clock(
        PORT,
        ClockAnchor {
            domain: ClockDomainId::MONOTONIC,
            stamp_ticks: 123_456,
            stamp_base: milliseconds,
            frame: now(1, 9600),
            calibration: TimestampProvenance::Carried,
        },
        RATE,
    )
    .unwrap();
    let batch: Vec<_> = (0..=24)
        .map(|n| {
            let mut event = stamp(123_456 + n * 20, MidiSync1::Clock);
            event.stamp.base = milliseconds;
            event
        })
        .collect();
    let ClockStatus::Stable(estimate) =
        app.observe_external_clock(PORT, &batch, MidiReadStats::new(0), now(1, 32_640))
    else {
        panic!("125 BPM after RF stamp calibration")
    };
    assert_eq!(estimate.as_of_frame, 32_640);
    assert_eq!(estimate.interval_twice, 1920);
    assert_eq!(estimate.bpm_milli(), Some(125_000));
}

#[test]
fn a_same_snapshot_reload_revokes_a_retained_external_tempo_candidate() {
    let mut app = app();
    let mut store = InMemoryStore::new();
    feed(&mut app, (0..=24).map(|n| n * 1_000));
    let now = now(1, 24_000);
    let candidate = app.preview_external_tempo(960, now).unwrap();
    let revision = app.workspace().session().revision();

    let controller = app.workspace_mut().session_mut().controller_mut();
    let baseline = controller.baseline_identity();
    assert!(controller.load(&store).is_err());
    controller.save(&mut store).unwrap();
    assert!(
        baseline.matches(controller),
        "failed load and save preserve authority"
    );
    assert_eq!(controller.live_revision(), revision);
    let original = controller.live().clone();
    controller.load(&store).unwrap();
    assert!(
        !baseline.matches(controller),
        "successful load replaces authority"
    );
    assert_eq!(controller.live_revision(), revision);
    assert_eq!(controller.live(), &original);
    assert!(matches!(
        app.external_clock_status(now),
        ClockStatus::Stable(_)
    ));

    assert!(matches!(
        app.confirm_external_tempo(&candidate, now),
        Err(ExternalClockError::StaleCandidate)
    ));
    assert_eq!(app.workspace().session().project(), &original);
    assert_eq!(app.workspace().session().revision(), revision);
    let new_candidate = app.preview_external_tempo(960, now).unwrap();
    assert_eq!(
        app.confirm_external_tempo(&new_candidate, now).unwrap().0,
        revision.0 + 1
    );
}
