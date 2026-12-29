use std::{cell::Cell, fs};

use ruviform_ui::BackendReport;
use synvelis_player::{EngineConfig, fixture::wav_pcm16};
use synvelis_project::{ContentDigest, ProjectOp, SourceState};
use synvelis_render::ExportJob;

use super::{
    super::{SynvelisApp, backup},
    media_name,
};

#[path = "../../../synvelis-project/tests/fixtures/freeze_track.rs"]
mod oracle;

#[test]
fn frozen_backup_rechecks_both_roots_after_head_publication() {
    let temp = tempfile::tempdir_in(synvelis_test_support::test_tmp_dir()).unwrap();
    let source = temp.path().join("project");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    app.project_new(source.to_str().unwrap(), Some("freeze"))
        .unwrap();
    let bytes = wav_pcm16(2, 48_000, 16);
    let digest = ContentDigest::sha256(&bytes);
    let raw = media_name(digest).unwrap();
    fs::create_dir_all(source.join(&raw).parent().unwrap()).unwrap();
    fs::write(source.join(&raw), bytes).unwrap();
    let c = app.workspace_mut().session_mut().controller_mut();
    oracle::apply(
        c,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    let asset_id = *c.live().assets.keys().next_back().unwrap();
    oracle::apply(
        c,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: digest.to_string(),
        },
    );
    let source_id = *c.live().sources.keys().next_back().unwrap();
    oracle::apply(
        c,
        ProjectOp::SetSourceState {
            source_id,
            state: SourceState::Verified,
        },
    );
    let (track, _) = oracle::add_cut(c, source_id);
    let engine = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 64,
    };
    app.freeze_track(track, engine, &ExportJob::new()).unwrap();
    app.project_save().unwrap();
    let c = app.workspace().session().controller();
    let binding = &c.live().frozen_tracks[&track];
    assert_eq!(binding.output.pcm_sha256, oracle::raw_pcm_digest());
    let derived = media_name(binding.artifact_digest).unwrap();
    let history = format!("snapshots/{}", c.saved().unwrap().head);
    app.unfreeze_track(track, &ExportJob::new()).unwrap();
    app.project_save().unwrap();
    let c = app.workspace().session().controller();
    assert!(c.live().frozen_tracks.is_empty());
    let saved = c.saved().unwrap();
    for (index, path) in [raw, derived, history].iter().enumerate() {
        for change_source in [false, true] {
            let dest = temp.path().join(format!("copy-{index}-{change_source}"));
            let file = if change_source { &source } else { &dest }.join(path);
            let original = fs::read(source.join(path)).unwrap();
            let mut replaced = original.clone();
            *replaced.last_mut().unwrap() ^= 1;
            let changed = Cell::new(false);
            let result = backup(&source, &dest, c.live().project_id, saved, &|| {
                if dest.join("HEAD").is_file() && !changed.replace(true) {
                    fs::write(&file, &replaced).unwrap();
                }
                false
            });
            assert!(changed.get());
            assert_eq!(fs::read(&file).unwrap(), replaced);
            let error = result
                .expect_err("replaced Freeze dependency accepted")
                .wire();
            assert_eq!(error.message, "content-changed");
            let details = error.details.unwrap();
            assert_eq!(details["state"], "incomplete");
            assert_eq!(details["destination_created"], true);
            if change_source {
                fs::write(&file, original).unwrap();
            }
        }
    }
    let dest = temp.path().join("changed-inventory");
    let extra = source.join(media_name(ContentDigest::sha256(b"late")).unwrap());
    let result = backup(&source, &dest, c.live().project_id, saved, &|| {
        if dest.join("HEAD").is_file() && !extra.exists() {
            fs::write(&extra, b"late").unwrap();
        }
        false
    });
    assert_eq!(fs::read(extra).unwrap(), b"late");
    assert_eq!(result.unwrap_err().reason, "inventory-changed");
}
