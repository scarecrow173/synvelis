//! Product-owned registration, inspection, origin edits, and original export
//! of bounded SMPTE files in a selected Project bundle.

use std::{
    cell::RefCell,
    io::Read as _,
    num::NonZeroU32,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use ruviform_io_file::{
    FileError, FileErrorKind, PublishEffect, PublishFailureKind,
    rooted::{FollowMode, RelativePath, RootedDir, RootedFile},
};
use ruviform_ui::ipc::{ErrorBody, codes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use synvelis_library::{
    BlobObject, BlobPublishError, CanonicalPublication, ContentDigest, DigestAlgorithm,
    PrincipalId, ProviderContext, ProviderErrorKind, PublishDurability, StagedBlobPublisher,
    commit_smpte_smf_with_canonical_publication,
};
use synvelis_project::{
    ClipId, LaneId, MediaTimeValue, Project, ProjectController, ProjectOp, ProjectRevision,
    SmpteSmfImportId, SnapshotCancel, SnapshotResolver, TrackId,
    controller::ProjectBaselineIdentity,
    smf::{
        SmfFormat,
        native_import::{
            MAX_NATIVE_SMF_IMPORT_BYTES, NativeSmfPrepareError, NativeSmfProjectIntent,
            NativeSmfProjectOrigin, NativeSmfProjectPlan, NativeSmfProjectPlanError,
            SmpteSmfClipIntent, SmpteSmfPlacementBasis, SmpteSmfPlacementError,
            SmpteSmfPlacementReceipt, SmpteSmfSourceRef, place_smpte_smf_clip, relocate_smpte_smf,
        },
        native_preview::{
            NativeSmfError, NativeSmfFramePosition, NativeSmfFrameSpan, NativeSmfSelection,
        },
    },
};

use super::{
    LibraryImportBinding, LibraryImportServices, SynvelisApp, expected_revision_param,
    invalid_params, project_mutation_gate, publish_new_smf, smf_io_body, string_param,
};

static NEXT_SMPTE_PLACEMENT_EPOCH: AtomicU64 = AtomicU64::new(1);

/// One token per observed live owner, without retaining per-request slots.
#[derive(Default)]
pub(super) struct SmptePlacementScope(RefCell<Option<(ProjectBaselineIdentity, u64)>>);

impl SmptePlacementScope {
    fn capture(&self, controller: &ProjectController) -> Result<u64, ErrorBody> {
        let mut stored = self.0.borrow_mut();
        if let Some((_, epoch)) = stored
            .as_ref()
            .filter(|(owner, _)| owner.matches(controller))
        {
            return Ok(*epoch);
        }
        let epoch = NEXT_SMPTE_PLACEMENT_EPOCH
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| ErrorBody::new(codes::SERVICE_ERROR, "SMPTE placement owner exhausted"))?;
        *stored = Some((controller.baseline_identity(), epoch));
        Ok(epoch)
    }

    fn matches(&self, controller: &ProjectController, epoch: u64) -> bool {
        self.0
            .borrow()
            .as_ref()
            .is_some_and(|(owner, current)| *current == epoch && owner.matches(controller))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SmpteAppPlacementBasis {
    owner_epoch: u64,
    source: SmpteSmfPlacementBasis,
}

impl SynvelisApp {
    pub(crate) fn project_import_smpte_smf(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let path = string_param(params, "path")?;
        let origin = absolute_origin_param(params)?;
        let session = self.workspace.session();
        let expected_revision = expected_revision_param(session, params)?;
        project_mutation_gate(session, "importing a SMPTE SMF original")?;
        self.ensure_project_import_idle()
            .map_err(crate::error::AppError::into_body)?;
        let ports = self.smpte_bundle_ports()?;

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

        // publish_original acquires the media-root writer lease internally
        // before its first write and returns it as a capability; commit
        // borrows the same object, so lease continuity from before
        // publication through project commit completion is structural.
        // Explicit GC takes the complementary exclusive lease and must
        // refuse while the original is published but not yet rooted.
        let (publication, read_back, materialization) = publish_original(ports, &plan)?;
        let session = self.workspace.session_mut();
        let receipt = commit_smpte_smf_with_canonical_publication(
            session.controller_mut(),
            &resolver,
            &plan,
            &read_back,
            &cancel,
            &publication,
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

    pub(crate) fn project_inspect_smpte_smf(&self, params: &Value) -> Result<Value, ErrorBody> {
        let import_id = SmpteSmfImportId::from_tagged(string_param(params, "import_id")?)
            .map_err(|e| invalid_params(e.to_string()))?;
        let rate = frame_rate_param(params)?;
        let ports = self.smpte_bundle_ports()?;
        let session = self.workspace.session();
        let project = session.project();
        let source = *project
            .smpte_smf_imports
            .get(&import_id)
            .ok_or_else(|| smpte_placement_body("not_found", "SMPTE SMF not found"))?;
        let bytes = read_project_original(ports, project, source)?;
        let placement = source
            .verified_placement(&bytes)
            .map_err(|_| readback_error())?;
        let frame_span = placement
            .frame_span(rate)
            .map_err(|error| smpte_placement_body("frame_grid", error.to_string()))?;
        let epoch = self.smpte_placement_scope.capture(session.controller())?;
        Ok(placement_json(
            SmpteSmfPlacementReceipt {
                basis: SmpteSmfPlacementBasis {
                    project_id: project.project_id,
                    revision: session.revision().0,
                    import_id,
                    original_digest: source.original_digest(),
                    absolute_origin: source.absolute_origin(),
                },
                placement,
                frame_span,
                changed: false,
            },
            rate,
            epoch,
        ))
    }

    pub(crate) fn project_relocate_smpte_smf(
        &mut self,
        params: &Value,
    ) -> Result<Value, ErrorBody> {
        let basis = placement_basis_param(params)?;
        let origin = absolute_origin_param(params)?;
        let rate = frame_rate_param(params)?;
        let ports = self.smpte_bundle_ports()?;
        let session = self.workspace.session();
        project_mutation_gate(session, "repositioning a SMPTE SMF original")?;
        self.ensure_project_import_idle()
            .map_err(crate::error::AppError::into_body)?;
        let source = self.current_smpte_source(&basis)?;
        let bytes = read_registered_original(ports, source)?;
        let session = self.workspace.session_mut();
        let receipt =
            relocate_smpte_smf(session.controller_mut(), basis.source, origin, &bytes, rate)
                .map_err(app_placement_error)?;
        if receipt.changed {
            session.notify_committed_change();
        }
        Ok(placement_json(receipt, rate, basis.owner_epoch))
    }

    pub(crate) fn project_export_smpte_original(&self, params: &Value) -> Result<Value, ErrorBody> {
        let basis = placement_basis_param(params)?;
        let path = string_param(params, "path")?;
        let ports = self.smpte_bundle_ports()?;
        let session = self.workspace.session();
        let source = self.current_smpte_source(&basis)?;
        let bytes = read_project_original(ports, session.project(), source)?;
        source
            .verify_original(&bytes)
            .map_err(|_| readback_error())?;
        publish_new_smf(Path::new(path), &bytes)
            .map_err(|error| smf_io_body("write", path, &error))?;
        let format = match source.format() {
            SmfFormat::Format0 => 0,
            SmfFormat::Format1 => 1,
        };
        Ok(json!({
            "import_id": basis.source.import_id,
            "format": format,
            "division_raw": source.division().to_raw(),
            "native_end": source.native_end(),
            "original_digest": source.original_digest(),
            "bytes": bytes.len(),
            "state": "exported-original",
            "absolute_origin_embedded": false,
        }))
    }

    pub(crate) fn project_place_smpte_clip(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let basis = placement_basis_param(params)?;
        let lane_id = LaneId::from_tagged(string_param(params, "lane_id")?)
            .map_err(|error| invalid_params(error.to_string()))?;
        let track_id = TrackId::from_tagged(string_param(params, "track_id")?)
            .map_err(|error| invalid_params(error.to_string()))?;
        let absolute_origin = absolute_origin_param(params)?;
        let rate = frame_rate_param(params)?;
        let ports = self.smpte_bundle_ports()?;
        project_mutation_gate(self.workspace.session(), "placing a SMPTE SMF clip")?;
        self.ensure_project_import_idle()
            .map_err(crate::error::AppError::into_body)?;
        let source = self.current_smpte_source(&basis)?;
        let bytes = read_registered_original(ports, source)?;
        let session = self.workspace.session_mut();
        let receipt = place_smpte_smf_clip(
            session.controller_mut(),
            SmpteSmfClipIntent {
                basis: basis.source,
                track_id,
                lane_id,
                absolute_origin,
            },
            &bytes,
            rate,
        )
        .map_err(app_placement_error)?;
        session.notify_committed_change();
        let playback = self.smpte_clip_status(receipt.clip.id);
        Ok(json!({
            "clip_id": receipt.clip.id,
            "import_id": receipt.clip.import_id,
            "lane_id": receipt.clip.lane_id,
            "track_id": track_id,
            "absolute_origin": receipt.clip.absolute_origin,
            "revision": receipt.revision.0,
            "frame_span": frame_span_json(receipt.frame_span, rate),
            "state": "placed-absolute",
            "playable": matches!(playback, Some(crate::engine::SmpteClipDelivery::Staged(_))),
            "playback": playback.as_ref().map_or("not-observed", crate::engine::SmpteClipDelivery::label),
        }))
    }

    pub(crate) fn project_remove_smpte_clip(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let basis = placement_basis_param(params)?;
        let clip_id = ClipId::from_tagged(string_param(params, "clip_id")?)
            .map_err(|error| invalid_params(error.to_string()))?;
        self.smpte_bundle_ports()?;
        project_mutation_gate(self.workspace.session(), "removing a SMPTE SMF clip")?;
        self.current_smpte_source(&basis)?;
        let session = self.workspace.session_mut();
        let clip = session
            .project()
            .smpte_smf_clips
            .get(&clip_id)
            .filter(|clip| clip.import_id == basis.source.import_id)
            .ok_or_else(|| {
                smpte_placement_body(
                    "project_basis",
                    "SMPTE clip is absent or belongs to another original",
                )
            })?;
        let lane_id = clip.lane_id;
        let revision = session
            .apply(
                ProjectOp::RemoveClip { clip_id },
                ProjectRevision(basis.source.revision),
            )
            .map_err(|error| smpte_placement_body("project_basis", error.to_string()))?;
        Ok(
            json!({ "clip_id": clip_id, "lane_id": lane_id, "revision": revision.0, "state": "removed" }),
        )
    }

    fn current_smpte_source(
        &self,
        basis: &SmpteAppPlacementBasis,
    ) -> Result<SmpteSmfSourceRef, ErrorBody> {
        let controller = self.workspace.session().controller();
        if !self
            .smpte_placement_scope
            .matches(controller, basis.owner_epoch)
        {
            return Err(smpte_placement_body(
                "project_basis",
                "SMPTE SMF placement belongs to another loaded project",
            ));
        }
        basis
            .source
            .current_source(controller)
            .map_err(|error| smpte_placement_body("project_basis", error.to_string()))
    }

    pub(crate) fn smpte_playback_binding(&self) -> Option<crate::smpte_delivery::SmpteBundleRead> {
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return None;
        };
        Some(crate::smpte_delivery::SmpteBundleRead {
            owner: self.workspace.session().controller().baseline_identity(),
            store: ports.store.clone(),
            blobs: std::sync::Arc::clone(&ports.blobs),
        })
    }

    fn smpte_bundle_ports(&self) -> Result<&LibraryImportServices, ErrorBody> {
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "SMPTE SMF originals require a selected local Project bundle",
            ));
        };
        Ok(ports)
    }
}

fn placement_basis_param(params: &Value) -> Result<SmpteAppPlacementBasis, ErrorBody> {
    serde_json::from_value(
        params
            .get("basis")
            .cloned()
            .ok_or_else(|| invalid_params("params.basis required"))?,
    )
    .map_err(|error| invalid_params(format!("invalid params.basis: {error}")))
}

fn absolute_origin_param(params: &Value) -> Result<MediaTimeValue, ErrorBody> {
    serde_json::from_value(params.get("absolute_origin").cloned().ok_or_else(|| {
        invalid_params("params.absolute_origin {value, numerator, denominator} required")
    })?)
    .map_err(|e| invalid_params(format!("invalid params.absolute_origin: {e}")))
}

fn frame_rate_param(params: &Value) -> Result<NonZeroU32, ErrorBody> {
    params
        .get("frame_rate")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .and_then(NonZeroU32::new)
        .ok_or_else(|| invalid_params("params.frame_rate (positive u32) required"))
}

fn smpte_placement_body(kind: &str, message: impl Into<String>) -> ErrorBody {
    let mut body = ErrorBody::new(codes::INVALID_PARAMS, message);
    body.details = Some(json!({ "smf_error": { "kind": kind } }));
    body
}

fn app_placement_error(error: SmpteSmfPlacementError) -> ErrorBody {
    match error {
        SmpteSmfPlacementError::Project(error) => {
            smpte_placement_body("project_basis", error.to_string())
        }
        SmpteSmfPlacementError::Frame(error) => {
            smpte_placement_body("frame_grid", error.to_string())
        }
        _ => readback_error(),
    }
}

fn frame_span_json(span: NativeSmfFrameSpan, rate: NonZeroU32) -> Value {
    let position = |value: NativeSmfFramePosition| {
        json!({
            "frame": value.frame,
            "fraction_numerator": value.fraction_numerator,
            "fraction_denominator": value.fraction_denominator,
        })
    };
    json!({
        "frame_rate": rate.get(),
        "start": position(span.start),
        "end": position(span.end),
    })
}

fn placement_json(receipt: SmpteSmfPlacementReceipt, rate: NonZeroU32, owner_epoch: u64) -> Value {
    json!({
        "basis": SmpteAppPlacementBasis { owner_epoch, source: receipt.basis },
        "native_end": receipt.placement.native_end,
        "placement": receipt.placement.placement,
        "frame_span": frame_span_json(receipt.frame_span, rate),
        "changed": receipt.changed,
        "state": "registered-original",
        "arrangement_clip": false,
        "playable": false,
    })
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
) -> Result<(CanonicalPublication, Vec<u8>, &'static str), ErrorBody> {
    // Acquire the writer lease before any write of this publication and
    // return it inside the capability — the commit path borrows the same
    // object, so continuity cannot be lost to a dropped/reacquired lease.
    let publication = CanonicalPublication::acquire(ports.store.media_root()).map_err(|e| {
        ErrorBody::new(codes::SERVICE_ERROR, format!("SMPTE SMF writer lease: {e}"))
    })?;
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
        publication,
        read_blob(blob, source.original_bytes().len())?,
        materialization,
    ))
}

fn read_project_original(
    ports: &LibraryImportServices,
    project: &Project,
    source: SmpteSmfSourceRef,
) -> Result<Vec<u8>, ErrorBody> {
    let asset = project
        .assets
        .get(&source.asset_id())
        .ok_or_else(readback_error)?;
    source.verify_asset(asset).map_err(|_| readback_error())?;
    read_registered_original(ports, source)
}

fn read_registered_original(
    ports: &LibraryImportServices,
    source: SmpteSmfSourceRef,
) -> Result<Vec<u8>, ErrorBody> {
    read_original_from_blob_port(&ports.store, ports.blobs.as_ref(), source)
}

pub(crate) fn read_original_from_blob_port(
    store: &synvelis_library::ImportStore,
    blobs: &dyn synvelis_library::ProjectBlobStore,
    source: SmpteSmfSourceRef,
) -> Result<Vec<u8>, ErrorBody> {
    let digest = ContentDigest::new(DigestAlgorithm::Sha256, source.original_digest().as_bytes());
    let object = store.blob_identity(&digest);
    let blob = blobs.open(&object).map_err(|_| readback_error())?;
    let len = usize::try_from(blob.byte_len)
        .ok()
        .filter(|&len| len <= MAX_NATIVE_SMF_IMPORT_BYTES)
        .ok_or_else(readback_error)?;
    read_blob(blob, len)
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
