//! Product-owned import of a bounded synchronous SMPTE SMF original.
//! Unlike preview, this requires an existing selected local Project bundle.

use std::{io::Read as _, path::Path};

use ruviform_io_file::{
    FileError, FileErrorKind, PublishEffect, PublishFailureKind,
    rooted::{FollowMode, RelativePath, RootedDir, RootedFile},
};
use ruviform_ui::ipc::{ErrorBody, codes};
use serde_json::{Value, json};
use synvelis_library::{
    BlobObject, BlobPublishError, ContentDigest, DigestAlgorithm, PrincipalId, ProviderContext,
    ProviderErrorKind, PublishDurability, StagedBlobPublisher,
};
use synvelis_project::{
    MediaTimeValue, SnapshotCancel, SnapshotResolver,
    smf::{
        native_import::{
            MAX_NATIVE_SMF_IMPORT_BYTES, NativeSmfPrepareError, NativeSmfProjectIntent,
            NativeSmfProjectOrigin, NativeSmfProjectPlan, NativeSmfProjectPlanError,
            commit_smpte_smf,
        },
        native_preview::{NativeSmfError, NativeSmfSelection},
    },
};

use super::{
    LibraryImportBinding, LibraryImportServices, SynvelisApp, expected_revision_param,
    invalid_params, project_mutation_gate, string_param,
};

impl SynvelisApp {
    pub(crate) fn project_import_smpte_smf(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let path = string_param(params, "path")?;
        let origin: MediaTimeValue =
            serde_json::from_value(params.get("absolute_origin").cloned().ok_or_else(|| {
                invalid_params("params.absolute_origin {value, numerator, denominator} required")
            })?)
            .map_err(|e| invalid_params(format!("invalid params.absolute_origin: {e}")))?;
        let session = self.workspace.session();
        let expected_revision = expected_revision_param(session, params)?;
        project_mutation_gate(session, "importing a SMPTE SMF original")?;
        self.ensure_project_import_idle()
            .map_err(crate::error::AppError::into_body)?;
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "SMPTE SMF import requires a selected local Project bundle",
            ));
        };

        let source = open_selected_source(Path::new(path))?;
        let cancel = SnapshotCancel::new();
        let resolver = SnapshotResolver::new();
        let plan = NativeSmfProjectPlan::prepare_from_reader(
            session.controller(),
            &resolver,
            NativeSmfProjectIntent {
                project_id: session.project().project_id,
                expected_revision,
                selection: NativeSmfSelection::Synchronous,
                origin: NativeSmfProjectOrigin::Absolute(origin),
            },
            source,
            &cancel,
        )
        .map_err(|e| preparation_body(&e))?;

        let (read_back, materialization) = publish_original(ports, &plan)?;
        let session = self.workspace.session_mut();
        let receipt = commit_smpte_smf(
            session.controller_mut(),
            &resolver,
            &plan,
            &read_back,
            &cancel,
        )
        .map_err(|e| {
            ErrorBody::new(codes::SERVICE_ERROR, format!("SMPTE SMF registration: {e}"))
        })?;
        session.notify_committed_change();
        Ok(json!({
            "import_id": receipt.id,
            "asset_id": receipt.asset_id,
            "revision": receipt.revision.0,
            "format": plan.prepared().format(),
            "division_raw": plan.prepared().division().to_raw(),
            "original_digest": plan.prepared().original_digest(),
            "materialization": materialization,
            "state": "registered-original",
            "saved": false,
            "playable": false,
        }))
    }
}

fn open_selected_source(path: &Path) -> Result<RootedFile, ErrorBody> {
    let leaf = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid_params("SMPTE SMF path must name a file"))?;
    let leaf =
        RelativePath::new(leaf).map_err(|_| invalid_params("invalid SMPTE SMF file name"))?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    RootedDir::open(parent)
        .and_then(|dir| dir.open_regular(&leaf, FollowMode::NoFollow))
        .map_err(|error| source_open_error(&error))
}

fn source_open_error(error: &FileError) -> ErrorBody {
    if error.kind() == FileErrorKind::NotRegularFile {
        return invalid_params("SMPTE SMF input must be a regular file, not a link");
    }
    let mut body = ErrorBody::new(
        codes::SERVICE_ERROR,
        "could not open the selected SMPTE SMF file",
    );
    body.details = Some(json!({ "file_error": { "kind": format!("{:?}", error.kind()) } }));
    body
}

fn preparation_body(error: &NativeSmfProjectPlanError) -> ErrorBody {
    let kind = match error {
        NativeSmfProjectPlanError::Prepare(
            NativeSmfPrepareError::MusicalOriginRequired
            | NativeSmfPrepareError::Preview(NativeSmfError::IndependentSelectionRequired),
        ) => "unsupported",
        NativeSmfProjectPlanError::Prepare(NativeSmfPrepareError::Preview(reason))
            if reason.is_unsupported_input() =>
        {
            "unsupported"
        }
        NativeSmfProjectPlanError::Prepare(_) => "invalid_smf",
        NativeSmfProjectPlanError::Read(_) => {
            return ErrorBody::new(codes::SERVICE_ERROR, error.to_string());
        }
        _ => "project_basis",
    };
    let mut body = invalid_params(error.to_string());
    body.details = Some(json!({ "smf_error": { "kind": kind } }));
    body
}

fn publish_original(
    ports: &LibraryImportServices,
    plan: &NativeSmfProjectPlan,
) -> Result<(Vec<u8>, &'static str), ErrorBody> {
    let source = plan.prepared();
    let digest = ContentDigest::new(DigestAlgorithm::Sha256, source.original_digest().as_bytes());
    let object = ports.store.blob_identity(&digest);
    let (blob, materialization) = match ports.blobs.open(&object) {
        Ok(blob) => (blob, "reused"),
        Err(error) if error.kind() == ProviderErrorKind::NotFound => {
            let mut cx =
                ProviderContext::new(PrincipalId::new("user").expect("static principal ID"));
            cx.limits.max_bytes = MAX_NATIVE_SMF_IMPORT_BYTES as u64;
            let publication = StagedBlobPublisher.publish_verified_buffer(
                source.original_bytes(),
                &digest,
                &ports.store.blob_path(&digest),
                PublishDurability::FileAndDirectorySync,
                &cx,
            );
            let materialization = match publication {
                Ok(_) => "created",
                Err(BlobPublishError::Publish(failure))
                    if failure.effect == PublishEffect::NotPublished
                        && failure.kind == PublishFailureKind::DestinationExists =>
                {
                    "reused"
                }
                // Fail closed on indeterminate or post-publish failures: no
                // Project entry and no second write on this call.
                Err(_) => {
                    return Err(ErrorBody::new(
                        codes::SERVICE_ERROR,
                        "SMPTE SMF original was not confirmed published",
                    ));
                }
            };
            (
                ports.blobs.open(&object).map_err(|_| readback_error())?,
                materialization,
            )
        }
        Err(_) => return Err(readback_error()),
    };
    Ok((
        read_blob(blob, source.original_bytes().len())?,
        materialization,
    ))
}

fn read_blob(blob: BlobObject, expected_len: usize) -> Result<Vec<u8>, ErrorBody> {
    let expected_len_u64 = expected_len as u64;
    if blob.byte_len != expected_len_u64 {
        return Err(readback_error());
    }
    let mut bytes = Vec::with_capacity(expected_len);
    blob.reader
        .take(expected_len_u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| readback_error())?;
    if bytes.len() != expected_len {
        return Err(readback_error());
    }
    Ok(bytes)
}

fn readback_error() -> ErrorBody {
    ErrorBody::new(
        codes::SERVICE_ERROR,
        "SMPTE SMF original read-back could not be verified",
    )
}
