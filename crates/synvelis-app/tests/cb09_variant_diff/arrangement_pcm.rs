//! Existing Arrangement composite adopt through the headless App command and real PCM.
use super::*;
use std::fs;

use super::pcm_fixture::{Scratch, add_clip, add_track, register_audio, verify_graph_wav};
use synvelis_player::fixture::{fixture_sample_f32, wav_pcm16};
use synvelis_project::{
    MusicalRange,
    variant::{ArrangementAdapter, ArrangementDomainMask},
};
use synvelis_workspace::ProjectSession;

const END: usize = 400;
const LIVE_FRAMES: usize = 448;

// Independent PCM math: at the fixed 120 BPM / PPQN960 map, two ticks
// are 50 exact 48k frames. The selected and foreign tracks each have
// fader 0.5. No graph plan or render output feeds this oracle.
fn expected(adopted: bool, frames: usize) -> Vec<Vec<f32>> {
    let mut windows = vec![(100, 50), (150, 150), (25, 200), (350, 250)];
    if adopted {
        windows.push((200, 100)); // B1 moves; A1 muted.
    } else {
        windows.extend([(0, 0), (50, 100)]);
    }
    (0..2)
        .map(|channel| {
            (0..frames)
                .map(|frame| {
                    windows.iter().fold(0.0f32, |mix, &(start, offset)| {
                        if (start..start + 50).contains(&frame) {
                            mix + 0.5 * fixture_sample_f32(channel, offset + frame - start)
                        } else {
                            mix
                        }
                    })
                })
                .collect()
        })
        .collect()
}

fn verify_pcm(session: &ProjectSession, media: &Path, path: PathBuf, adopted: bool) {
    verify_graph_wav(
        session.controller(),
        media,
        path,
        END,
        expected(adopted, LIVE_FRAMES),
        if adopted { 5 } else { 6 },
    );
}

#[test]
#[allow(clippy::too_many_lines)] // Composite authoring, one adopt/Undo/Redo/reopen lifecycle.
fn arrangement_composite_adopt_preserves_foreign_pcm_and_one_undo_unit() {
    let root = Scratch(bundle_dir("arrangement-pcm"));
    let bundle = root.0.join("project");
    let media = bundle.join("media");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some("arrangement-pcm"))
        .unwrap();
    let tempo = &app.workspace().session().project().tempo_map;
    assert_eq!(tempo.ppqn, 960);
    assert_eq!(tempo.tempo_events.len(), 1);
    assert_eq!(tempo.tempo_events[0].tick, 0);
    assert_eq!(tempo.tempo_events[0].bpm_milli, 120_000);

    let bytes = wav_pcm16(2, 48_000, 512);
    let (source, original) = register_audio(&mut app, &media, &bytes);
    let (a, lane_a) = add_track(&mut app, "selected A");
    let (b, lane_b) = add_track(&mut app, "selected B");
    let (_, lane_foreign) = add_track(&mut app, "foreign");
    let a1 = add_clip(&mut app, lane_a, source, 0, 0);
    let a2 = add_clip(&mut app, lane_a, source, 4, 50);
    let b1 = add_clip(&mut app, lane_b, source, 2, 100);
    let b2 = add_clip(&mut app, lane_b, source, 6, 150);
    let foreign = add_clip(&mut app, lane_foreign, source, 1, 200);
    let outside = add_clip(&mut app, lane_a, source, 14, 250);
    let authored = app.workspace().session().project().clone();
    let scope = VariantScope::Arrangement {
        tracks: vec![a, b],
        time: MusicalRange::try_new(MusicalTick::new(0), MusicalTick::new(12)).unwrap(),
        fields: ArrangementDomainMask {
            clips: true,
            notes: false,
        },
    };
    let adapter = ArrangementAdapter::new();
    let mut store = DirectoryBranchContentStore::new(bundle.join("branch-content"));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let forked = fork_variant_set(
        controller,
        &adapter,
        &mut store,
        &SnapshotResolver::new(),
        scope,
        &SnapshotCancel::new(),
    )
    .unwrap();
    for op in [
        ProjectOp::SetClipMuted {
            clip_id: a1,
            muted: true,
        },
        ProjectOp::MoveClip {
            clip_id: b1,
            anchor: TimeAnchor::Musical(MusicalTick::new(8)),
        },
    ] {
        let revision = controller.live().variant_sets[&forked.variant_set].branches
            [&forked.candidate]
            .content
            .revision();
        edit_branch(
            controller,
            &adapter,
            &mut store,
            &BranchEditIntent {
                variant_set: forked.variant_set,
                branch: forked.candidate,
                expected_branch_revision: revision,
                op,
            },
        )
        .unwrap();
    }
    assert_eq!(controller.live().clips, authored.clips);
    assert_eq!(controller.live().sources, authored.sources);
    let mut fixture = DiffFixture {
        app,
        bundle,
        variant_set: forked.variant_set,
        adopted: forked.adopted,
        candidate: forked.candidate,
    };
    let view = fixture.open_view();
    let pin = fixture.pin(fixture.candidate);
    let session = fixture.app.workspace().session();
    let before = session.project().clone();
    let revision = session.revision();
    verify_pcm(session, &media, root.0.join("before-adopt.wav"), false);

    let response = fixture
        .action(
            &view,
            json!({
                "action": "adopt",
                "approval": "explicit-composite-test",
                "branch": serde_json::to_value(pin.branch).unwrap(),
                "revision": pin.revision.0,
            }),
        )
        .unwrap();
    assert_eq!(response["ok"], json!(true));
    let session = fixture.app.workspace().session();
    let after = session.project().clone();
    assert_eq!(session.revision().0, revision.0 + 1);
    assert_eq!(
        after.variant_sets[&forked.variant_set].adopted,
        forked.candidate
    );
    assert!(after.clips[&a1].muted);
    assert_eq!(
        after.clips[&b1].placement.anchor,
        TimeAnchor::Musical(MusicalTick::new(8))
    );
    for clip in [a2, b2, foreign, outside] {
        assert_eq!(after.clips[&clip], before.clips[&clip]);
    }
    assert_eq!(after.sources, before.sources);
    assert_eq!(after.assets, before.assets);
    verify_pcm(session, &media, root.0.join("adopt.wav"), true);

    let session = fixture.app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    verify_pcm(session, &media, root.0.join("undo.wav"), false);
    assert!(session.redo().unwrap());
    assert_eq!(session.project(), &after);
    verify_pcm(session, &media, root.0.join("redo.wav"), true);
    fixture.app.project_save().unwrap();
    fixture.app.project_reload().unwrap();
    let reloaded = fixture.app.workspace().session();
    assert_eq!(reloaded.project().clips, after.clips);
    assert_eq!(
        reloaded.project().variant_sets[&forked.variant_set].adopted,
        forked.candidate
    );
    assert_eq!(
        reloaded.project().sources[&source].content_digest,
        after.sources[&source].content_digest
    );
    verify_pcm(reloaded, &media, root.0.join("reopened.wav"), true);
    assert_eq!(fs::read(original).unwrap(), bytes);
}
