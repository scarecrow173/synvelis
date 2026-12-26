//! Product mounted read-only `AudioClip` branch comparison (#1899).
use std::path::{Path, PathBuf};

use ruviform_ui::BackendReport;
use synvelis_app::SynvelisApp;
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, MusicalDuration, MusicalTick, PlaybackMapping,
    ProjectOp, SourceFrame, SourceRange, TimeAnchor,
};

#[path = "audio_branch_mounted/fixture.rs"]
mod fixture;
#[cfg(feature = "gpui-test")]
#[path = "audio_branch_mounted/gpui.rs"]
mod gpui;
#[path = "audio_branch_mounted/headless.rs"]
mod headless;
#[path = "cb09_variant_diff/pcm_fixture.rs"]
mod pcm_fixture;
#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "audio_branch_mounted/real.rs"]
mod real;

fn apply_op(app: &mut SynvelisApp, op: ProjectOp) {
    let session = app.workspace_mut().session_mut();
    session.apply(op, session.revision()).unwrap();
}
