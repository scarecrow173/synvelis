//! Actual source-node PCM on two independently placed instances.
use synvelis_project::{
    ClipExtent, ClipPlacement, MusicalDuration, MusicalTick, TimeAnchor,
    control::clip_gain::target_of,
};

use super::*;

fn placement(
    c: &mut ProjectController,
    lane: synvelis_project::LaneId,
    source: SourceId,
    tick: i64,
) -> ClipId {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(tick)),
                extent: ClipExtent::Musical(MusicalDuration::new(8).unwrap()),
            },
            playback: natural_playback(5, 200),
        },
    );
    *c.live().clips.keys().next_back().unwrap()
}

fn gain_target(c: &mut ProjectController, clip: ClipId, base: f64) -> ParameterTargetId {
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "placement amplitude".into(),
            owner: ControlOwner::Clip(clip),
            role: ParameterRole::ClipGain,
            time_scope: AutomationTimeScope::ClipLocal,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base,
        },
    );
    target_of(c.live(), clip).unwrap()
}

fn selected_assignment(
    c: &mut ProjectController,
    target: ParameterTargetId,
) -> ModulationAssignmentId {
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::StepSeq {
                values: vec![0.0, 1.0],
                step: BeatPoint::new(1, 480).unwrap(),
            },
        },
    );
    let source = *c.live().control.sources.keys().last().unwrap();
    apply(
        c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.5,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    *c.live().control.assignments.keys().last().unwrap()
}

fn oracle(pcm: &[Vec<f32>], start: usize, len: usize, selected: usize, edited: bool) {
    // 120 BPM / 48 kHz / PPQN 960: exactly 25 frames per tick.
    // Two distinct placements share the 200-frame portion of the same
    // source, offset 5. The other placement has fixed half amplitude.
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), len);
        for (i, actual) in plane.iter().enumerate() {
            let frame = start + i;
            let expected = if (selected..selected + 200).contains(&frame) {
                let local = frame - selected;
                let high = local / 50 % 2 == 1;
                let captured = (48..52).contains(&local);
                let coefficient = if high {
                    if edited && !captured {
                        0.5_f32
                    } else {
                        0.75_f32
                    }
                } else {
                    0.25_f32
                };
                fixture_sample_f32(channel, 5 + local) * coefficient
            } else if (400..600).contains(&frame) {
                fixture_sample_f32(channel, 5 + frame - 400) * 0.5_f32
            } else if (900..1000).contains(&frame) {
                fixture_sample_f32(channel, frame - 900)
            } else {
                0.0_f32
            };
            if expected == 0.0 {
                assert_eq!(actual.abs().to_bits(), 0, "{frame}/{channel}");
            } else {
                assert_eq!(actual.to_bits(), expected.to_bits(), "{frame}/{channel}");
            }
        }
    }
}

fn reopen_clip_gain(
    c: &mut ProjectController,
    root: &Path,
    moved: &[Vec<f32>],
    moved_wav: &[Vec<f32>],
) -> ProjectController {
    let bundle = root.join("bundle");
    let mut store = synvelis_project::DirectoryBundleStore::create(&bundle).unwrap();
    c.save(&mut store).unwrap();
    drop(store);
    let store = synvelis_project::DirectoryBundleStore::open_existing(bundle).unwrap();
    let mut fresh = controller();
    fresh.load(&store).unwrap();
    assert_eq!(fresh.live(), c.live());
    assert_eq!(rt_pcm(&fresh, root, 128, 0, 8), moved);
    assert_eq!(
        wav_pcm(&fresh, root, "clip-reopened.wav", 0, 1024, 64),
        moved_wav
    );
    fresh
}

#[test]
fn clip_gain_bake_shared_source_real_live_wav_seek_move_and_bundle_reopen() {
    let root = scratch("linked-clip-gain");
    let mut c = controller();
    assert_eq!(c.live().ppqn.0, 960);
    let source = import_stereo(&mut c, &root, 800);
    let selected_lane = lane(&mut c);
    let sibling_lane = lane(&mut c);
    let foreign_lane = lane(&mut c);
    let selected = placement(&mut c, selected_lane, source, 4);
    let sibling = placement(&mut c, sibling_lane, source, 16);
    let foreign = add_clip(&mut c, foreign_lane, source, 900, 1000);
    let target = gain_target(&mut c, selected, 0.25);
    gain_target(&mut c, sibling, 0.5);
    assert_eq!(target_of(c.live(), foreign), None);
    let assignment = selected_assignment(&mut c, target);
    let source_payload = fs::read(root.join("s.wav")).unwrap();
    let before = c.live().clone();
    let before_fingerprint = routing_fingerprint(&before);
    let live = rt_pcm(&c, &root, 64, 0, 16);
    let wav = wav_pcm(&c, &root, "clip-before.wav", 0, 1024, 32);
    oracle(&live, 0, 1024, 100, false);
    oracle(&wav, 0, 1024, 100, false);
    assert_eq!(live, wav);

    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: Range::try_new(
            SessionFrame::new(148).unwrap(),
            SessionFrame::new(152).unwrap(),
        )
        .unwrap(),
        sample_rate: 48_000,
        max_points: 4,
    };
    let command = prepare_bake(intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    assert_eq!(c.apply(command).unwrap().0, intent.revision.0 + 1);
    let applied = c.live().clone();
    assert_eq!(applied.control, before.control);
    assert_eq!(applied.clips, before.clips);
    assert_eq!(applied.sources, before.sources);
    assert_ne!(routing_fingerprint(&applied), before_fingerprint);
    assert_eq!(rt_pcm(&c, &root, 128, 0, 8), live);
    assert_eq!(wav_pcm(&c, &root, "clip-baked.wav", 0, 1024, 64), wav);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &applied);

    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: assignment,
            depth: Some(0.25),
            enabled: None,
        },
    );
    oracle(&rt_pcm(&c, &root, 64, 112, 3), 112, 192, 100, true);
    oracle(
        &wav_pcm(&c, &root, "clip-edited.wav", 112, 304, 64),
        112,
        192,
        100,
        true,
    );

    // An unchanged-span move moves only the selected placement's result.
    apply(
        &mut c,
        ProjectOp::MoveClip {
            clip_id: selected,
            anchor: TimeAnchor::Musical(MusicalTick::new(28)),
        },
    );
    assert_eq!(c.live().baked_automation, applied.baked_automation);
    assert_eq!(c.live().clips[&sibling], before.clips[&sibling]);
    assert_eq!(c.live().clips[&foreign], before.clips[&foreign]);
    let moved = rt_pcm(&c, &root, 64, 0, 16);
    let moved_wav = wav_pcm(&c, &root, "clip-moved.wav", 0, 1024, 128);
    oracle(&moved, 0, 1024, 700, true);
    oracle(&moved_wav, 0, 1024, 700, true);
    assert_eq!(moved, moved_wav);
    oracle(&rt_pcm(&c, &root, 32, 743, 3), 743, 96, 700, true);
    oracle(
        &wav_pcm(&c, &root, "clip-seek.wav", 743, 839, 32),
        743,
        96,
        700,
        true,
    );

    let fresh = reopen_clip_gain(&mut c, &root, &moved, &moved_wav);
    assert_eq!(fs::read(root.join("s.wav")).unwrap(), source_payload);
    assert_eq!(fresh.live().sources, before.sources);
    fs::remove_dir_all(root).unwrap();
}
