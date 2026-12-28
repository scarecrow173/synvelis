//! Native selected CFR I420 originals with independently checked Freeze V1 media.
use super::*;
use std::sync::atomic::AtomicBool;

use ruviform_media_core::TimeBase;
use synvelis_player::matroska_picture::{
    MatroskaCfrStep, MatroskaTrackPin, VerifiedMatroskaPicture,
};
use synvelis_project::picture::PtsInterval;

const PROFILE: &str = "matroska-freeze-saved-directory/1";

#[derive(Clone, Copy)]
enum NativeFacts {
    Exact,
    WrongOrdinal,
    WrongClock,
    WrongEnd,
    Vfr,
    WrongDefaultDuration,
    WrongCodec,
    GappedPts,
}

struct NativeSave {
    digest: ContentDigest,
    head: String,
    first: bool,
}

// Change only selected, known bytes of the synthetic fixture; never alter
// a decoder, source pin, or the SDK fixture itself.
fn substitute(bytes: &mut [u8], before: &[u8], after: &[u8]) {
    assert_eq!(before.len(), after.len());
    let indices: Vec<_> = bytes
        .windows(before.len())
        .enumerate()
        .filter_map(|(i, value)| (value == before).then_some(i))
        .collect();
    assert_eq!(indices.len(), 1);
    let at = indices[0];
    bytes[at..at + before.len()].copy_from_slice(after);
}

fn native_bytes(first: bool, facts: NativeFacts) -> Vec<u8> {
    let mut bytes = native_cut_mkv::mixed_native_mkv();
    if !first {
        // A genuinely different original with independent Y, U and V
        // samples, preserving all selected track geometry and clocks.
        substitute(
            &mut bytes,
            &[0xa3, 0x8a, 0x87, 0, 0, 0x80, 20, 20, 230, 230, 128, 128],
            &[0xa3, 0x8a, 0x87, 0, 0, 0x80, 32, 32, 192, 192, 100, 150],
        );
        substitute(
            &mut bytes,
            &[0xa3, 0x8a, 0x87, 0, 40, 0x80, 230, 230, 20, 20, 128, 128],
            &[0xa3, 0x8a, 0x87, 0, 40, 0x80, 192, 192, 32, 32, 104, 152],
        );
    }
    let selected = bytes
        .windows(8)
        .position(|v| v == [0xd7, 0x81, 0x07, 0x73, 0xc5, 0x82, 0x03, 0x85])
        .unwrap();
    match facts {
        NativeFacts::WrongDefaultDuration => substitute(
            &mut bytes[selected..],
            &[0x23, 0xe3, 0x83, 0x84, 0x02, 0x62, 0x5a, 0x00],
            &[0x23, 0xe3, 0x83, 0x84, 0x02, 0x62, 0x5a, 0x01],
        ),
        NativeFacts::WrongCodec => substitute(
            &mut bytes[selected..],
            &[0x2e, 0xb5, 0x24, 0x84, b'I', b'4', b'2', b'0'],
            &[0x2e, 0xb5, 0x24, 0x84, b'Y', b'V', b'1', b'2'],
        ),
        NativeFacts::GappedPts => substitute(
            &mut bytes[selected..],
            &[0xa3, 0x8a, 0x87, 0, 40, 0x80],
            &[0xa3, 0x8a, 0x87, 0, 80, 0x80],
        ),
        _ => {}
    }
    bytes
}

fn save_native(f: &Fixture, first: bool, facts: NativeFacts) -> NativeSave {
    let bytes = native_bytes(first, facts);
    let digest = ContentDigest::sha256(&bytes);
    let path = cas(&f.source, digest);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    let mut service = f.service.borrow_mut();
    let app = service.app_mut();
    op(
        app,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    let asset_id = *app
        .workspace()
        .session()
        .project()
        .assets
        .keys()
        .next_back()
        .unwrap();
    let mut clock = PictureClock { num: 1, den: 25 };
    let mut reference = PictureRef {
        asset_id,
        asset_digest: digest,
        stream_id: 1,
        source_time_base: clock,
        source_in: 5,
        duration: 2,
        source_end: 7,
        vfr: None,
    };
    match facts {
        NativeFacts::WrongOrdinal => reference.stream_id = 0,
        NativeFacts::WrongClock => {
            clock.den = 30;
            reference.source_time_base = clock;
        }
        NativeFacts::WrongEnd => reference.source_end = 8,
        NativeFacts::Vfr => reference.vfr = Some(vec![PtsInterval { start: 5, end: 7 }]),
        _ => {}
    }
    edit_picture(
        app,
        Some(PictureEditV1 {
            origin: PictureOrigin::Sample {
                frame: if first { 4800 } else { 1000 },
                rate: 48_000,
            },
            sequence_clock: clock,
            items: vec![PictureItem::Clip(reference)],
        }),
    );
    app.project_save().unwrap();
    NativeSave {
        digest,
        head: saved_head(f),
        first,
    }
}

fn native_pair() -> (FrozenSaves, NativeSave, NativeSave) {
    let frozen = frozen_saves();
    let first = save_native(&frozen.fixture, true, NativeFacts::Exact);
    let current = save_native(&frozen.fixture, false, NativeFacts::Exact);
    assert_ne!(first.digest, current.digest);
    (frozen, first, current)
}

fn assert_native(c: &ProjectController, root: &Path, save: &NativeSave) {
    let picture = c.live().picture.as_ref().unwrap();
    assert_eq!(picture.sequence_clock, PictureClock { num: 1, den: 25 });
    assert_eq!(
        picture.origin,
        PictureOrigin::Sample {
            frame: if save.first { 4800 } else { 1000 },
            rate: 48_000,
        }
    );
    let [PictureItem::Clip(reference)] = picture.items.as_slice() else {
        panic!("expected one selected original");
    };
    assert_eq!(reference.asset_digest, save.digest);
    assert_eq!(reference.stream_id, 1);
    assert_eq!(
        (
            reference.source_in,
            reference.duration,
            reference.source_end
        ),
        (5, 2, 7)
    );
    assert!(reference.vfr.is_none());
    let cancel = AtomicBool::new(false);
    let original =
        VerifiedMatroskaPicture::read(&root.join("media"), save.digest, &cancel).unwrap();
    let pin = original
        .resolve_video_ordinal(reference.stream_id, &cancel)
        .unwrap();
    assert_eq!(
        pin,
        MatroskaTrackPin {
            number: 7,
            uid: 901
        }
    );
    assert_eq!(
        original
            .open(pin, &cancel)
            .unwrap()
            .track()
            .default_duration_ns,
        Some(40_000_000)
    );
    let grid = TimeBase::new(1, 25).unwrap();
    let mut reader = original.open_cfr(pin, grid, &cancel).unwrap();
    let mut frames = Vec::new();
    let mut eof = false;
    for _ in 0..16 {
        match reader.step().unwrap() {
            MatroskaCfrStep::Progress => {}
            MatroskaCfrStep::Frame(frame) => {
                let image = frame.source;
                let y = image.plane(0).unwrap();
                frames.push((
                    frame.frame_index,
                    image.pts().value(),
                    [y.row(0).unwrap(), y.row(1).unwrap()].concat(),
                    image.plane(1).unwrap().row(0).unwrap().to_vec(),
                    image.plane(2).unwrap().row(0).unwrap().to_vec(),
                ));
            }
            MatroskaCfrStep::End => {
                eof = true;
                break;
            }
        }
    }
    assert!(eof);
    let expected = if save.first {
        [
            (5, 200_000_000, vec![20, 20, 230, 230], vec![128], vec![128]),
            (6, 240_000_000, vec![230, 230, 20, 20], vec![128], vec![128]),
        ]
    } else {
        [
            (5, 200_000_000, vec![32, 32, 192, 192], vec![100], vec![150]),
            (6, 240_000_000, vec![192, 192, 32, 32], vec![104], vec![152]),
        ]
    };
    assert_eq!(frames, expected);
}

#[test]
fn save_as_native_matroska_and_freeze_reopen_with_the_original_offline() {
    let (frozen, _, picture) = native_pair();
    let (_root, dest, reopened) = fork_frozen(frozen);
    assert_native(reopened.workspace().session().controller(), &dest, &picture);
}

#[test]
fn save_as_mixed_freeze_rejects_a_second_container_even_when_only_historical() {
    use crate::save_as::wire;
    let FrozenSaves { mut fixture, .. } = frozen_saves();
    save_native(&fixture, true, NativeFacts::Exact);
    save_picture(&fixture, false, PictureFacts::Exact);
    let before = files(&fixture.source);
    let owner = fixture.service.borrow().app().project_info();
    let dest = fixture.root.0.join("mixed-fork");
    let job = wire::begin_migration(&mut fixture.rt, &dest);
    let refused = wire::wait(&mut fixture.rt, &fixture.service, job, "incomplete");
    assert_eq!(refused["reason"], "unsupported-project-profile");
    assert!(!dest.exists());
    assert_eq!(fixture.service.borrow().app().project_info(), owner);
    assert_eq!(files(&fixture.source), before);
}

#[test]
fn native_matroska_freeze_same_saved_edition_and_history_reopen() {
    let (
        FrozenSaves {
            fixture,
            track,
            historical_head,
            historical,
            current,
            ..
        },
        first,
        picture,
    ) = native_pair();
    let (root, dest, reopened) = verified_copy_as(fixture, PROFILE);
    let c = reopened.workspace().session().controller();
    assert_eq!(c.live().frozen_tracks[&track], current);
    assert_native(c, &dest, &picture);
    assert_pcm(c, &dest, track, 16, root.0.join("native-current.wav"));
    let earlier = historic(&dest, c.live().project_id, &first.head);
    assert_native(&earlier, &dest, &first);
    assert_eq!(earlier.live().frozen_tracks[&track], current);
    assert_pcm(
        &earlier,
        &dest,
        track,
        16,
        root.0.join("native-history.wav"),
    );
    let frozen_only = historic(&dest, c.live().project_id, &historical_head);
    assert!(frozen_only.live().picture.is_none());
    assert_eq!(frozen_only.live().frozen_tracks[&track], historical);
    assert_pcm(
        &frozen_only,
        &dest,
        track,
        0,
        root.0.join("frozen-history.wav"),
    );
}

#[test]
fn native_matroska_history_then_freeze_disjoint_snapshots() {
    let mut picture = None;
    let FrozenSaves {
        fixture,
        track,
        historical_head,
        historical,
        current,
        ..
    } = frozen_saves_after(|f| {
        picture = Some(save_native(f, true, NativeFacts::Exact));
        edit_picture(f.service.borrow_mut().app_mut(), None);
    });
    let picture = picture.unwrap();
    let (root, dest, reopened) = verified_copy_as(fixture, PROFILE);
    let c = reopened.workspace().session().controller();
    assert!(c.live().picture.is_none());
    assert_eq!(c.live().frozen_tracks[&track], current);
    assert_pcm(c, &dest, track, 16, root.0.join("current-only-freeze.wav"));
    let old_picture = historic(&dest, c.live().project_id, &picture.head);
    assert!(old_picture.live().frozen_tracks.is_empty());
    assert_native(&old_picture, &dest, &picture);
    let old_frozen = historic(&dest, c.live().project_id, &historical_head);
    assert!(old_frozen.live().picture.is_none());
    assert_eq!(old_frozen.live().frozen_tracks[&track], historical);
    assert_pcm(
        &old_frozen,
        &dest,
        track,
        0,
        root.0.join("past-only-freeze.wav"),
    );
}

#[test]
fn native_matroska_freeze_requires_every_historic_original_and_derived() {
    let (
        FrozenSaves {
            mut fixture,
            raw,
            historical,
            ..
        },
        first,
        _,
    ) = native_pair();
    for (name, digest) in [
        ("missing-native-history", first.digest),
        ("missing-freeze-original", raw),
        ("missing-freeze-history", historical.artifact_digest),
    ] {
        let blob = cas(&fixture.source, digest);
        let bytes = fs::read(&blob).unwrap();
        fs::remove_file(&blob).unwrap();
        refusal(&mut fixture, name, "missing-or-nonregular-file");
        fs::write(blob, bytes).unwrap();
    }
    let blob = cas(&fixture.source, first.digest);
    let bytes = fs::read(&blob).unwrap();
    let mut altered = bytes.clone();
    altered[0] ^= 1;
    fs::write(&blob, altered).unwrap();
    refusal(
        &mut fixture,
        "corrupt-native-history",
        "unqualified-picture-original",
    );
    fs::write(blob, bytes).unwrap();
    let blob = cas(&fixture.source, historical.artifact_digest);
    let mut bytes = fs::read(&blob).unwrap();
    bytes[0] ^= 1;
    fs::write(blob, bytes).unwrap();
    refusal(
        &mut fixture,
        "corrupt-freeze-history",
        "invalid-frozen-output",
    );
}

#[test]
fn native_matroska_freeze_refuses_wrong_historical_selected_stream_and_cfr_facts() {
    for facts in [
        NativeFacts::WrongOrdinal,
        NativeFacts::WrongClock,
        NativeFacts::WrongEnd,
        NativeFacts::Vfr,
        NativeFacts::WrongDefaultDuration,
        NativeFacts::WrongCodec,
        NativeFacts::GappedPts,
    ] {
        let FrozenSaves { mut fixture, .. } = frozen_saves();
        let first = save_native(&fixture, true, NativeFacts::Exact);
        let invalid = save_native(&fixture, true, facts);
        if matches!(
            facts,
            NativeFacts::WrongOrdinal
                | NativeFacts::WrongClock
                | NativeFacts::WrongEnd
                | NativeFacts::Vfr
        ) {
            // An earlier valid witness for this exact digest must not
            // authorize differently authored historical reference facts.
            assert_eq!(first.digest, invalid.digest);
        } else {
            assert_ne!(first.digest, invalid.digest);
        }
        save_native(&fixture, false, NativeFacts::Exact);
        refusal(
            &mut fixture,
            "wrong-native-history",
            "unqualified-picture-original",
        );
    }
}

#[test]
fn native_matroska_freeze_refuses_both_container_kinds_even_historical_only() {
    for avi_first in [true, false] {
        let FrozenSaves { mut fixture, .. } = frozen_saves();
        if avi_first {
            save_picture(&fixture, true, PictureFacts::Exact);
            save_native(&fixture, false, NativeFacts::Exact);
        } else {
            save_native(&fixture, true, NativeFacts::Exact);
            save_picture(&fixture, false, PictureFacts::Exact);
        }
        refusal(
            &mut fixture,
            "third-picture-kind",
            "unsupported-project-profile",
        );
    }
}

#[test]
fn native_matroska_freeze_refuses_third_processor_or_actual_native_smf() {
    let (FrozenSaves { mut fixture, .. }, _, _) = native_pair();
    assert_third_processor_refused(&mut fixture);
    let (FrozenSaves { mut fixture, .. }, _, _) = native_pair();
    assert_third_native_smf_refused(&mut fixture);
}
