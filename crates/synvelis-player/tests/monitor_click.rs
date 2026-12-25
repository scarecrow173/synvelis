//! Independent media-clock oracle; no wall clock, endpoint or audio codec needed.
use synvelis_player::MonitorRunReport;
use synvelis_player::monitor_rt::cue::{CueError, CuePlan, CuePlayback};
use synvelis_project::{MusicalTick, TempoEventDto, TempoMapData};

fn plan(map: &TempoMapData, beats: i64) -> Result<CuePlan, CueError> {
    CuePlan::prepare(
        1,
        map,
        48_000,
        MusicalTick::ZERO..MusicalTick::new(beats * 960),
    )
}

fn stream(first: i64, repeat: bool) -> CuePlayback {
    plan(&TempoMapData::default(), 4)
        .unwrap()
        .start(first, repeat, 0, Some(48_000))
        .unwrap()
}

fn render(mut cursor: CuePlayback, total: usize, step: usize) -> Vec<f32> {
    let mut result = Vec::new();
    while result.len() < total {
        let count = (total - result.len()).min(step);
        let mut report = MonitorRunReport {
            playback: vec![vec![0.375; count]],
            monitor: vec![vec![0.0; count]],
            frames: count as u64,
        };
        cursor.mix_monitor(&mut report).unwrap();
        assert!(
            report.playback[0]
                .iter()
                .all(|x| x.to_bits() == 0.375_f32.to_bits())
        );
        result.extend_from_slice(&report.monitor[0]);
    }
    result
}

#[test]
fn four_four_and_tempo_change_use_actual_tick_mapping() {
    let mut map = TempoMapData::default();
    let four = plan(&map, 4).unwrap();
    let events: Vec<_> = four.events().iter().map(|e| (e.frame, e.accent)).collect();
    assert_eq!(
        events,
        [(0, true), (24_000, false), (48_000, false), (72_000, false)]
    );
    assert_eq!(plan(&map, 5).unwrap().events()[4].frame, 96_000);
    map.tempo_events.push(TempoEventDto {
        tick: 960,
        bpm_milli: 60_000,
    });
    map.revision = 1;
    let changed = plan(&map, 4).unwrap();
    assert_eq!(changed.tempo_revision(), 1);
    assert_eq!(
        changed.events().iter().map(|e| e.frame).collect::<Vec<_>>(),
        [0, 24_000, 72_000, 120_000]
    );
    assert_eq!(
        changed.start(0, false, 0, Some(48_000)).unwrap_err(),
        CueError::Epoch
    );
}

#[test]
fn click_only_appears_once_per_beat_at_any_partition_and_wrap() {
    let single = render(stream(0, true), 96_001, 96_001);
    let onsets: Vec<_> = single
        .iter()
        .enumerate()
        .filter_map(|(i, x)| (*x != 0.0 && (i == 0 || single[i - 1] == 0.0)).then_some(i))
        .collect();
    assert_eq!(onsets, [0, 24_000, 48_000, 72_000, 96_000]);
    assert!(single[0] > single[24_000]);
    assert_eq!(single[0].to_bits(), single[96_000].to_bits());
    for step in [1, 31, 64, 127, 23_999, 24_000, 48_000, 96_000] {
        assert_eq!(render(stream(0, true), 96_001, step), single);
    }
    assert_eq!(render(stream(23_999, false), 3, 1), single[23_999..24_002]);
    assert!(
        render(stream(24_001, false), 128, 31)
            .iter()
            .all(|x| *x == 0.0)
    );
    assert_eq!(
        render(stream(95_999, true), 3, 1),
        [0.0, single[0], single[1]]
    );
    assert_eq!(render(stream(95_999, false), 3, 1), [0.0; 3]);
}

#[test]
fn no_implicit_meter_output_tempo_or_work_beyond_budget() {
    let mut map = TempoMapData::default();
    assert_eq!(
        plan(&map, 4).unwrap().start(0, false, 0, None).unwrap_err(),
        CueError::Output
    );
    map.signature_events[0].numerator = 3;
    assert_eq!(plan(&map, 4).unwrap_err(), CueError::Meter);
    map.signature_events.clear();
    assert_eq!(plan(&map, 4).unwrap_err(), CueError::Meter);
    let mut map = TempoMapData::default();
    map.tempo_events.clear();
    assert_eq!(plan(&map, 4).unwrap_err(), CueError::Timing);
    let mut cursor = CuePlan::prepare(
        1,
        &TempoMapData::default(),
        48_000,
        MusicalTick::ZERO..MusicalTick::new(1),
    )
    .unwrap()
    .start(0, true, 0, Some(48_000))
    .unwrap();
    let mut report = MonitorRunReport {
        monitor: vec![vec![0.; 1024]],
        playback: vec![],
        frames: 1024,
    };
    assert_eq!(cursor.mix_monitor(&mut report), Err(CueError::Capacity));
    assert!(report.monitor[0].iter().all(|v| *v == 0.0));
}

#[test]
fn empty_boundary_fragments_do_not_spend_the_sixteen_pulse_slots() {
    let cursor = || {
        CuePlan::prepare(
            1,
            &TempoMapData::default(),
            48_000,
            MusicalTick::new(-1)..MusicalTick::new(1),
        )
        .unwrap()
        .start(24, true, 0, Some(48_000))
        .unwrap()
    };
    // [-25, 25): after a seek to 24, no previous pulse tail may play.
    // Sixteen complete laps plus two click-free edge fragments fit one packet.
    let output = render(cursor(), 825, 825);
    let split = render(cursor(), 825, 31);
    assert_eq!(output, split);
    for (frame, sample) in output.into_iter().enumerate() {
        let active = (26..801).contains(&frame) && (frame - 26) % 50 < 25;
        assert_eq!(sample != 0.0, active, "frame {frame}");
    }
    let mut too_many = MonitorRunReport {
        frames: 827,
        monitor: vec![vec![0.375; 827]],
        playback: vec![],
    };
    assert_eq!(cursor().mix_monitor(&mut too_many), Err(CueError::Capacity));
    assert!(
        too_many.monitor[0]
            .iter()
            .all(|s| s.to_bits() == 0.375_f32.to_bits())
    );
}

#[test]
fn contiguous_cue_regions_keep_the_original_pulse_across_each_join() {
    let map = TempoMapData::default();
    let tick = MusicalTick::new;
    let prepare =
        |ranges: &[_]| CuePlan::prepare_selected(1, &map, 48_000, tick(0)..tick(960), ranges);
    let whole = render(stream(0, false), 160, 160);
    let play = |plan: CuePlan| plan.start(0, false, 0, Some(48_000)).unwrap();
    let contiguous = prepare(&[tick(0)..tick(1), tick(1)..tick(2), tick(2)..tick(960)]).unwrap();
    assert_eq!(contiguous.events().len(), 1);
    assert_eq!(render(play(contiguous), 160, 17), whole);

    let gap = prepare(&[tick(0)..tick(1), tick(2)..tick(960)]).unwrap();
    let gated = render(play(gap), 160, 11);
    assert_eq!(gated[..25], whole[..25]);
    assert!(gated[25..].iter().all(|sample| *sample == 0.0));
    assert_eq!(
        prepare(&[tick(0)..tick(2), tick(1)..tick(960)]).unwrap_err(),
        CueError::Timing
    );
}

#[test]
fn repeat_origin_keeps_intro_only_on_the_first_continuous_pass() {
    let prepare = || {
        CuePlan::prepare(
            7,
            &TempoMapData::default(),
            48_000,
            MusicalTick::ZERO..MusicalTick::new(2),
        )
        .unwrap()
    };
    // First window [0,50); the exclusive repeat region [25,50)
    // contains no event. Even many silent laps must not spend voice
    // slots or replay the intro's beat. Repartitioning preserves PCM.
    let cursor = || {
        prepare()
            .start_repeating_from(0, 25, 0, Some(48_000))
            .unwrap()
    };
    let expected = render(stream(0, false), 50, 50);
    let one = render(cursor(), 96_001, 96_001);
    let split = render(cursor(), 96_001, 31);
    assert_eq!(one, split);
    assert_eq!(one[..50], expected);
    assert!(one[50..].iter().all(|value| *value == 0.0));

    // A direct start/seek inside the region has never played the
    // intro, so the same prepared plan is silent from that origin.
    let seek = prepare()
        .start_repeating_from(25, 25, 0, Some(48_000))
        .unwrap();
    assert!(render(seek, 1_024, 127).iter().all(|value| *value == 0.0));
    for invalid in [-1, 50] {
        assert_eq!(
            prepare()
                .start_repeating_from(0, invalid, 0, Some(48_000))
                .unwrap_err(),
            CueError::Timing
        );
    }
}
