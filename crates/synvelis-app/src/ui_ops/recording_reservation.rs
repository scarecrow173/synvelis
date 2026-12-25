//! Explicit reservation inspection and metadata-only cancellation on the
//! actual selected local Recorder owner. There is deliberately no arbitrary
//! staging path, implicit prepare, discard, or source adoption in this wire.

use super::{SynvelisApp, invalid};
use crate::{app::LibraryImportBinding, recording::RecorderError};
use ruviform_ui::ipc::ErrorBody;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
};
use synvelis_project::{ProjectRevision, RecordingSessionId};

fn require_absent(path: &Path) -> Result<(), ErrorBody> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(invalid(format!(
            "unqualified external Project root: {}",
            path.display()
        ))),
        Err(error) => Err(invalid(format!("cannot observe Project root: {error}"))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelParams {
    session_id: String,
    content_hash: String,
    manifest_digest: String,
    expected_revision: u64,
    confirm: bool,
}

impl SynvelisApp {
    fn selected_retirement_bundle(&self) -> Result<PathBuf, ErrorBody> {
        let selected = self
            .bundle_path
            .as_ref()
            .map(PathBuf::from)
            .filter(|_| self.store.is_some())
            .ok_or_else(|| invalid("reservation retirement requires selected local bundle"))?;
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(invalid(
                "external/unbound recording authority is unsupported",
            ));
        };
        if ports.store.media_root() != selected.join("media")
            || Arc::strong_count(&ports.publisher) > 1
            || self.frozen_saves.has_pinned_roots()
            || self.vcs_backend.is_some()
            || !self.ui.variant_diff.sessions.is_empty()
            || !self.ui.variant_diff.publish.is_empty()
            || !self.workspace.session().project().variant_sets.is_empty()
        {
            return Err(invalid(
                "reservation retirement cannot qualify all pinned Project roots",
            ));
        }
        crate::app::project_mutation_gate(
            self.workspace.session(),
            "retiring a recording reservation",
        )?;
        // Do not assume an unbound/degraded VCS backend means there
        // is no repository. Branch payloads and VCS roots require a
        // separate complete inventory, not this local-only proof.
        let actual = selected
            .canonicalize()
            .map_err(|error| invalid(format!("selected bundle: {error}")))?;
        require_absent(&actual.join("branch-content"))?;
        for parent in actual.ancestors() {
            require_absent(&parent.join(".git"))?;
        }
        Ok(selected)
    }

    pub(crate) fn op_recorder_reservation(&self) -> Result<Value, ErrorBody> {
        let selected = self.selected_retirement_bundle()?;
        let session = self.workspace.session();
        let observation = self
            .recorder
            .inspect_reservation(session, &selected)
            .map_err(RecorderError::into_body)?;
        let blocked = session
            .controller()
            .recording_session_has_retirement(observation.session_id());
        Ok(json!({
            "state": if blocked { "retired_or_pending_reconciliation" } else { "reserved" },
            "session_id": observation.session_id().to_tagged(),
            "content_hash": observation.content_hash(),
            "manifest_digest": observation.manifest_digest().to_string(),
            "expected_revision": session.revision().0,
            "reserved_ids": observation.reserved_ids().iter().map(u128::to_string).collect::<Vec<_>>(),
        }))
    }

    pub(crate) fn op_recorder_cancel_reservation(
        &mut self,
        params: &Value,
    ) -> Result<Value, ErrorBody> {
        let params: CancelParams = serde_json::from_value(params.clone())
            .map_err(|error| invalid(format!("reservation retirement parameters: {error}")))?;
        if !params.confirm {
            return Err(invalid(
                "explicit reservation retirement confirmation is required",
            ));
        }
        let session_id = RecordingSessionId::from_tagged(&params.session_id)
            .map_err(|error| invalid(format!("params.session_id: {error}")))?;
        let expected_revision = ProjectRevision(params.expected_revision);
        let selected = self.selected_retirement_bundle()?;
        let session = self.workspace.session_mut();
        if session.revision() != expected_revision {
            return Err(invalid("reservation retirement revision changed"));
        }
        let observed = self
            .recorder
            .inspect_reservation(session, &selected)
            .map_err(RecorderError::into_body)?;
        if observed.session_id() != session_id
            || observed.content_hash() != params.content_hash
            || observed.manifest_digest().to_string() != params.manifest_digest
        {
            return Err(invalid("observed reservation identity changed"));
        }
        // The service thread owns this Stopped recorder and the Project
        // session. The local store separately acquires the actual HEAD
        // lease, verifies all local roots and publishes the exact ledger.
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| invalid("selected store changed"))?;
        let receipt = store
            .persist_recording_retirement(
                session.controller_mut(),
                &selected,
                expected_revision,
                &observed,
            )
            .map_err(|error| RecorderError::Project(error.to_string()).into_body())?;
        Ok(json!({
            "action": "cancel_reservation",
            "state": "cancelled",
            "session_id": receipt.reservation.session_id().to_tagged(),
            "content_hash": receipt.reservation.content_hash(),
            "manifest_digest": receipt.reservation.manifest_digest().to_string(),
            "ledger_digest": receipt.ledger_digest.to_string(),
            "reserved_ids": receipt.reservation.reserved_ids().iter().map(u128::to_string).collect::<Vec<_>>(),
            "allocator_floor": receipt.allocator_floor.to_string(),
            "revision": expected_revision.0,
            "raw_retained": true,
            "active": true,
        }))
    }
}
