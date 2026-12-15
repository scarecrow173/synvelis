//! Single-graph delivery: sample oracle, rollback, publish races and pins.
use ruviform_audio_core::SampleFormat;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_project::{ProjectController, ProjectOp};
use synvelis_render::{ExportJob, ExportRequest, ExportStage, PcmExpect, TailPolicy};
#[path = "support/delivery.rs"]
mod delivery;
use delivery::{
    add_clip, apply, controller, engine, freeze, import, leftover_temps, request, scratch,
};
use synvelis_render::export::stems::{Publication, Stem, StemError, StemSet, export_stems};

fn fixture(label: &str) -> (PathBuf, ProjectController, Vec<Stem>, ExportRequest) {
    let root = scratch(label);
    let wav = root.join("source.wav");
    write_fixture(&wav, 2, 48_000, 1024).unwrap();
    let mut c = controller();
    let source = import(&mut c, &root, &wav).commit.source_id;
    let mut items = Vec::new();
    for i in 0..3_usize {
        apply(
            &mut c,
            ProjectOp::AddTrack {
                name: format!("stem_{i}"),
            },
        );
        let track_id = *c.live().tracks.keys().next_back().unwrap();
        apply(&mut c, ProjectOp::AddLane { track_id });
        let lane = *c.live().lanes.keys().next_back().unwrap();
        if c.live().routing.strip_of_track(track_id).is_none() {
            apply(&mut c, ProjectOp::AddTrackStrip { track_id });
        }
        let strip = c.live().routing.strip_of_track(track_id).unwrap().id;
        let offset = i * 7;
        add_clip(&mut c, lane, source, 0, 512, 48_000, offset as u64);
        let expect_pcm = Some(Box::new(move |planes: &[Vec<f32>]| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(ch, data)| {
                    data.len() == 508
                        && data.iter().enumerate().all(|(index, sample)| {
                            let expected = if index < 499 {
                                fixture_sample_f32(ch, index + 13 + offset)
                            } else {
                                0.0
                            };
                            sample.to_bits() == expected.to_bits()
                        })
                })
        }) as PcmExpect);
        items.push(Stem {
            strip,
            path: root.join(format!("stem{i}.wav")),
            tail: TailPolicy::Known(3 * i as u64 + 3),
            expect_pcm,
        });
    }
    let req = request(
        root.join("must-not-exist.wav"),
        engine(48_000, 2, 64),
        13,
        512,
        Some(TailPolicy::Known(9)),
        13,
        SampleFormat::F32,
        vec![],
        64,
    );
    (root, c, items, req)
}

#[test]
fn ordered_post_fader_taps_share_range_tail_and_do_not_mutate_live() {
    let (root, c, mut stems, req) = fixture("stems-ordered");
    let snapshot = freeze(&c, &root);
    let paths: Vec<_> = stems.iter().map(|s| s.path.clone()).collect();
    stems.reverse();
    let result = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, stems),
        &ExportJob::new(),
        None,
    )
    .unwrap();
    assert!(result.complete());
    assert_eq!(result.frames, 508);
    assert_eq!(result.outcomes.len(), 3);
    for (path, (_, published, _, digest)) in paths.iter().zip(&result.outcomes) {
        assert_eq!(path, published);
        assert_eq!(
            *digest,
            <[u8; 32]>::from(Sha256::digest(fs::read(path).unwrap()))
        );
    }
    assert_eq!(*c.live(), snapshot.project);
    assert_eq!(c.live_revision(), snapshot.ids.live_revision);
    assert!(!root.join("must-not-exist.wav").exists());
    assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
}

#[test]
fn failed_second_verification_drops_the_entire_staged_set() {
    let (root, c, mut stems, req) = fixture("stems-verify");
    let snapshot = freeze(&c, &root);
    stems[1].expect_pcm = Some(Box::new(|_| false));
    let result = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, stems),
        &ExportJob::new(),
        None,
    );
    assert!(
        matches!(result, Err(StemError::Failed(ExportStage::Verify, _))),
        "{result:?}"
    );
    assert!((0..3).all(|i| !root.join(format!("stem{i}.wav")).exists()));
    assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
}

#[test]
fn competing_create_at_publish_keeps_first_and_never_attempts_third() {
    let (root, c, mut stems, req) = fixture("stems-contended");
    let snapshot = freeze(&c, &root);
    let raced = stems[1].path.clone();
    stems[1].expect_pcm = Some(Box::new(move |_| {
        fs::write(&raced, b"owner").unwrap();
        true
    }));
    let mut result = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, stems),
        &ExportJob::new(),
        None,
    )
    .unwrap();
    assert!(!result.complete());
    assert!(matches!(result.outcomes[0].2, Publication::Published(_)));
    let Publication::Failed(failure) = &mut result.outcomes[1].2 else {
        panic!("failure receipt required")
    };
    assert_eq!(
        failure.kind(),
        ruviform_io_file::PublishFailureKind::DestinationExists
    );
    // Ruviform deliberately does not delete retained files on publish failure.
    // An explicit recovery handle authorizes cleanup of this stage only.
    if let Some(retained) = failure.take_recovery_handle() {
        retained.cleanup().unwrap();
    }
    assert!(matches!(result.outcomes[2].2, Publication::NotPublished));
    assert!(root.join("stem0.wav").exists());
    assert_eq!(fs::read(root.join("stem1.wav")).unwrap(), b"owner");
    assert!(!root.join("stem2.wav").exists());
    assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
}

#[test]
fn rejects_duplicates_unknown_tail_or_changed_snapshot_before_output() {
    for n in 0..6 {
        let (root, c, mut stems, req) = fixture("stems-rejected");
        let mut snapshot = freeze(&c, &root);
        let pin = match n {
            0 => {
                stems[1].strip = stems[0].strip;
                StemSet::freeze(&snapshot, req, stems)
            }
            1 => {
                stems[1].path = root.join("./stem0.wav");
                StemSet::freeze(&snapshot, req, stems)
            }
            2 => {
                stems[1].tail = TailPolicy::Estimated(2);
                StemSet::freeze(&snapshot, req, stems)
            }
            3 => {
                let pin = StemSet::freeze(&snapshot, req, stems);
                snapshot.project.clips.clear();
                pin
            }
            4 => {
                snapshot.project.sources.clear();
                StemSet::freeze(&snapshot, req, stems)
            }
            _ => {
                let pin = StemSet::freeze(&snapshot, req, stems);
                snapshot.ids.tempo_revision += 1;
                pin
            }
        };
        let result = export_stems(&snapshot, pin, &ExportJob::new(), None);
        assert!(matches!(
            result,
            Err(StemError::Failed(ExportStage::Preflight, _))
        ));
        assert!((0..3).all(|i| !root.join(format!("stem{i}.wav")).exists()));
        assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
    }
}
