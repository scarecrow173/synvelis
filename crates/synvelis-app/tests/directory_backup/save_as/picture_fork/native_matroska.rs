//! Bounded native CFR I420 Matroska-only new identity; no preview decoder
//! or display authority. Both native originals and ordinary PCM are
//! synthetic test-owned material.
use super::*;
use std::sync::atomic::AtomicBool;

use ruviform_media_core::TimeBase;
use synvelis_player::matroska_picture::{
    MatroskaCfrStep, MatroskaTrackPin, VerifiedMatroskaPicture,
};
use synvelis_project::ProjectController;

#[path = "../../../../../synvelis-test-support/fixtures/native_cut_mkv.rs"]
mod native_cut_mkv;

const NATIVE_SAMPLE: i64 = 1000;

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

// Modify known bytes of the synthetic *test-owned* original, not any
// decoder or dependency. Distinct old/new content, same selected track.
fn substitute(bytes: &mut [u8], before: &[u8], after: &[u8]) {
    assert_eq!(before.len(), after.len());
    let indices = bytes
        .windows(before.len())
        .enumerate()
        .filter_map(|(i, value)| (value == before).then_some(i))
        .collect::<Vec<_>>();
    assert_eq!(indices.len(), 1);
    let at = indices[0];
    bytes[at..at + before.len()].copy_from_slice(after);
}

fn original(first: bool, facts: NativeFacts) -> Vec<u8> {
    let mut bytes = native_cut_mkv::mixed_native_mkv();
    if !first {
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

fn native_edition(
    asset: (AssetId, ContentDigest),
    first: bool,
    facts: NativeFacts,
) -> PictureEditV1 {
    let mut result = edition(
        asset,
        7,
        if first { 5 } else { 6 },
        if first { 2 } else { 1 },
        if first { 4800 } else { NATIVE_SAMPLE },
    );
    let PictureItem::Clip(clip) = &mut result.items[0] else {
        unreachable!()
    };
    clip.stream_id = 1;
    match facts {
        NativeFacts::WrongOrdinal => clip.stream_id = 0,
        NativeFacts::WrongClock => {
            clip.source_time_base.den = 30;
            result.sequence_clock.den = 30;
        }
        NativeFacts::WrongEnd => clip.source_end = 8,
        NativeFacts::Vfr => clip.vfr = Some(vec![PtsInterval { start: 5, end: 7 }]),
        _ => {}
    }
    result
}

fn assert_native(c: &ProjectController, root: &Path, digest: ContentDigest, first: bool) {
    let picture = c.live().picture.as_ref().unwrap();
    let [PictureItem::Clip(reference)] = picture.items.as_slice() else {
        panic!("one clip")
    };
    assert_eq!(reference.asset_digest, digest);
    assert_eq!(reference.stream_id, 1);
    assert_eq!(reference.source_end, 7);
    assert_eq!(picture.sequence_clock, PictureClock { num: 1, den: 25 });
    assert_eq!(reference.source_in, if first { 5 } else { 6 });
    assert_eq!(reference.duration, if first { 2 } else { 1 });
    assert!(reference.vfr.is_none());
    let cancel = AtomicBool::new(false);
    let original = VerifiedMatroskaPicture::read(&root.join("media"), digest, &cancel).unwrap();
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
    let mut reader = original
        .open_cfr(pin, TimeBase::new(1, 25).unwrap(), &cancel)
        .unwrap();
    let mut actual = Vec::new();
    let mut eof = false;
    for _ in 0..16 {
        match reader.step().unwrap() {
            MatroskaCfrStep::Progress => {}
            MatroskaCfrStep::Frame(frame) => {
                let image = frame.source;
                let y = image.plane(0).unwrap();
                actual.push((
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
    let expected = if first {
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
    assert_eq!(actual, expected);
}

struct NativeFixture {
    f: Fixture,
    old: (AssetId, ContentDigest),
    new: (AssetId, ContentDigest),
    old_head: String,
}

fn setup_native(facts: NativeFacts) -> NativeFixture {
    let f = Fixture::new(false);
    add_audio(&f);
    let old = register(&f, &original(true, NativeFacts::Exact));
    edit(&f, native_edition(old, true, NativeFacts::Exact));
    let old_head = {
        let mut service = f.service.borrow_mut();
        let app = service.app_mut();
        app.project_save().unwrap();
        let c = app.workspace().session().controller();
        assert_native(c, &f.source, old.1, true);
        let head = c.saved().unwrap().head.clone();
        let session = app.workspace_mut().session_mut();
        assert!(session.undo().unwrap()); // old picture
        assert!(session.undo().unwrap()); // old asset registration
        assert!(session.project().picture.is_none());
        assert!(!session.project().assets.contains_key(&old.0));
        session
            .apply(
                ProjectOp::AddTrack {
                    name: "ordinary fixture track".into(),
                },
                session.revision(),
            )
            .unwrap();
        // Actual later Saved HEAD has no old picture or old asset.
        app.project_save().unwrap();
        assert_ne!(
            app.workspace().session().controller().saved().unwrap().head,
            head
        );
        head
    };
    let new = register(&f, &original(false, facts));
    assert_ne!(new.0, old.0);
    assert_ne!(new.1, old.1);
    edit(&f, native_edition(new, false, facts));
    rename(
        f.service.borrow_mut().app_mut(),
        "unsaved native replacement and trim",
    );
    establish_source_guard(&f);
    assert!(blob(&f.source, old.1).is_file());
    assert!(f.source.join("snapshots").join(&old_head).is_file());
    assert!(
        !f.service
            .borrow()
            .app()
            .workspace()
            .session()
            .project()
            .assets
            .contains_key(&old.0)
    );
    NativeFixture {
        f,
        old,
        new,
        old_head,
    }
}

#[test]
#[allow(clippy::too_many_lines)] // complete explicit copy, new owner and fresh native/PCM readback.
fn save_as_native_matroska_only_fixed_live_history_and_actual_pcm_reopen() {
    let NativeFixture {
        mut f,
        old,
        new,
        old_head,
    } = setup_native(NativeFacts::Exact);
    let before = files(&f.source);
    let info = f.service.borrow().app().project_info();
    let (mut expected, history, old_follower) = {
        let service = f.service.borrow();
        let c = service.app().workspace().session().controller();
        assert_ne!(c.saved().unwrap().revision, c.live_revision());
        let follower = PictureFollower::bind(c).unwrap();
        // Only authored request selection is exercised here; this is NOT
        // a new native decoder in PictureFollower or a display assertion.
        let target = follower
            .request(c, NATIVE_SAMPLE, 48_000)
            .unwrap()
            .unwrap()
            .target();
        assert_eq!(target.source_tick, 6);
        assert_eq!(target.digest, new.1);
        assert_eq!(target.stream_id, 1);
        assert_native(c, &f.source, new.1, false);
        (
            c.live().clone(),
            c.history_states().cloned().collect::<Vec<_>>(),
            follower,
        )
    };
    let edition_digest = expected.picture.as_ref().unwrap().identity().unwrap();
    let new_id = ProjectId::new(0x1717);
    expected.project_id = new_id;
    let dest = f.root.0.join("native-copy");
    let stale_dest = f.root.0.join("stale-native");
    let stale_params = pending_params(&mut f, &stale_dest);
    let job = begin(&mut f, &dest);
    let copy = wait_state(&mut f, job, "verified-copy");
    assert_eq!(copy["switched"], false);
    assert_eq!(copy["project_id"], new_id.to_tagged());
    assert_eq!(copy["source_project_id"], info["project_id"]);
    assert_eq!(copy["source_revision"], info["revision"]);
    assert_eq!(copy["saved_revision"], info["revision"]);
    assert_eq!(f.service.borrow().app().project_info(), info);
    assert_eq!(
        f.service
            .borrow()
            .app()
            .workspace()
            .session()
            .controller()
            .history_states()
            .cloned()
            .collect::<Vec<_>>(),
        history
    );
    assert_eq!(files(&f.source), before);
    assert_independent_store(&dest, &expected);
    assert!(!dest.join("snapshots").join(old_head).exists());
    assert!(!blob(&dest, old.1).exists());
    assert_eq!(
        fs::read(blob(&dest, new.1)).unwrap(),
        fs::read(blob(&f.source, new.1)).unwrap()
    );
    assert_eq!(
        call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap()["state"],
        "adopting"
    );
    assert_eq!(wait_state(&mut f, job, "switched")["switched"], true);
    {
        let service = f.service.borrow();
        let c = service.app().workspace().session().controller();
        assert_eq!(c.live(), &expected);
        assert_eq!(
            c.live().picture.as_ref().unwrap().identity().unwrap(),
            edition_digest
        );
        assert!(c.history_states().next().is_none());
        assert!(!c.has_recording_retirement_authority());
        assert_eq!(c.saved().unwrap().revision, c.live_revision());
        assert!(matches!(
            old_follower.request(c, NATIVE_SAMPLE, 48_000),
            Err(PictureError::Stale)
        ));
        assert_native(c, &dest, new.1, false);
    }
    assert!(call(&mut f, "syn.project.save_as.begin", stale_params).is_err());
    assert!(!stale_dest.exists());
    assert_eq!(files(&f.source), before);
    fs::rename(&f.source, f.root.0.join("offline")).unwrap();
    assert!(!f.source.exists());
    let mut fresh = make_app();
    let opened = fresh.project_open(dest.to_str().unwrap()).unwrap();
    assert_eq!(opened["project_id"], new_id.to_tagged());
    let c = fresh.workspace().session().controller();
    assert_eq!(c.live(), &expected);
    let fresh_request = PictureFollower::bind(c)
        .unwrap()
        .request(c, NATIVE_SAMPLE, 48_000)
        .unwrap()
        .unwrap();
    assert_eq!(fresh_request.target().source_tick, 6);
    assert_eq!(fresh_request.target().stream_id, 1);
    assert_native(c, &dest, new.1, false);
    assert_ordinary_pcm(&fresh, &dest, f.root.0.join("ordinary.wav"));
}
