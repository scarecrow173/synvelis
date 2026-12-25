//! Product entry for an atomic explicit, recording-provenance-linked Comp.
use std::path::Path;

use ruviform_media_core::Fact;
use ruviform_media_reader::SourceFrame;
use serde::Deserialize;
use serde_json::{Value, json};
use synvelis_library::BlobWriteLease;
use synvelis_player::resolver::open_verified;
use synvelis_project::{ActivateGroupedComp, Command, GroupedCompMedia, Project, ProjectRevision};

use super::{
    RecorderError, RecordingBundleAuthority, recording_bundle_io, recording_sha_namespace,
};
use crate::{SynvelisApp, app::LibraryImportBinding};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    expected_revision: u64,
    selection: ActivateGroupedComp,
}

// Declared length alone is not proof of decodable source coverage. Check
// the exact last required frame of each content-addressed canonical source,
// including the transition extensions, using the real playback decoder.
fn verify_media(
    project: &Project,
    needed: GroupedCompMedia,
    media: &Path,
) -> Result<(), RecorderError> {
    let (mut reader, format, declared, _) =
        open_verified(project, needed.source_id, media).map_err(recording_bundle_io)?;
    let end = u64::try_from(needed.required_end.value()).map_err(recording_bundle_io)?;
    if end == 0
        || format.sample_rate.get() != needed.sample_rate
        || !matches!(declared, Fact::Known(frames) if frames >= end)
    {
        return Err(RecorderError::Plan(
            "grouped Comp source rate/coverage differs from decoded canonical media".into(),
        ));
    }
    let final_frame = SourceFrame(end - 1);
    reader
        .seek_source_frame(final_frame)
        .map_err(recording_bundle_io)?;
    if reader.position() != final_frame {
        return Err(RecorderError::Io(
            "grouped Comp source seek did not reach required final frame".into(),
        ));
    }
    let channels = usize::try_from(format.layout.channels()).map_err(recording_bundle_io)?;
    let mut samples = vec![0.0; channels];
    let mut planes: Vec<&mut [f32]> = samples.chunks_mut(1).collect();
    let outcome = reader
        .read_planar(&mut planes, 1)
        .map_err(recording_bundle_io)?;
    if outcome.frames != 1 || reader.position() != SourceFrame(end) {
        return Err(RecorderError::Io(
            "grouped Comp source lacks required decodable extent".into(),
        ));
    }
    Ok(())
}

impl SynvelisApp {
    /// Activate explicitly selected corresponding recorded comps together.
    /// No implicit link, auto-selection, source edit or hardware-sync claim.
    /// # Errors
    /// Stale selection, active recording, incompatible correspondence,
    /// missing/invalid canonical media or failed atomic Project commit.
    pub fn op_grouped_comp_activate(
        &mut self,
        params: &Value,
    ) -> Result<Value, ruviform_ui::ipc::ErrorBody> {
        self.activate_grouped_comp(params)
            .map_err(RecorderError::into_body)
    }

    fn activate_grouped_comp(&mut self, params: &Value) -> Result<Value, RecorderError> {
        let request: Request = serde_json::from_value(params.clone())
            .map_err(|e| RecorderError::Spec(e.to_string()))?;
        if self.recorder.active() {
            return Err(RecorderError::Phase(
                "stop and commit/discard the active recording first",
            ));
        }
        // The current monitor route accepts driver-supplied playback PCM
        // and cannot yet certify a simultaneous grouped-take switch.
        self.monitoring
            .require_no_session("grouped Comp activation")
            .map_err(RecorderError::Spec)?;
        let session = self.workspace.session_mut();
        if session.revision() != ProjectRevision(request.expected_revision) {
            return Err(RecorderError::Spec("stale grouped Comp revision".into()));
        }
        let needs = request
            .selection
            .required_media(session.project())
            .map_err(|e| RecorderError::Plan(e.to_string()))?;
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(RecorderError::Io(
                "grouped Comp requires an explicitly selected local Project bundle".into(),
            ));
        };
        let bundle = Path::new(self.bundle_path.as_deref().ok_or_else(|| {
            RecorderError::Io("selected local recording bundle is unavailable".into())
        })?);
        let media = ports.store.media_root();
        let authority = RecordingBundleAuthority::open_existing(bundle, media)?;
        let original_sha = authority.sha.as_ref().ok_or_else(|| {
            RecorderError::Io("selected canonical media namespace missing".into())
        })?;
        let lease = BlobWriteLease::acquire(media).map_err(recording_bundle_io)?;
        for need in needs {
            verify_media(session.project(), need, media)?;
        }
        let current_media = authority.current_media(bundle, media)?;
        let sha = recording_sha_namespace(&current_media)?.ok_or_else(|| {
            RecorderError::Io("selected canonical media namespace disappeared".into())
        })?;
        if !lease.covers_media_root(media)
            || sha.dir_identity().map_err(recording_bundle_io)?
                != original_sha.dir_identity().map_err(recording_bundle_io)?
        {
            return Err(RecorderError::Io(
                "selected canonical media namespace changed".into(),
            ));
        }
        let members = request.selection.members.len();
        let revision = session
            .controller_mut()
            .apply(Command {
                expected_revision: ProjectRevision(request.expected_revision),
                op: request.selection,
            })
            .map_err(|e| RecorderError::Project(e.to_string()))?;
        session.notify_committed_change();
        Ok(json!({"action":"activate_grouped_comp","members":members,"revision":revision.0}))
    }
}
