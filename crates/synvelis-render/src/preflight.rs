//! Preflight: every refusal that must fire *before* output begins —
//! range/tail/destination/capability checks, then per-clip source
//! registration, verification state and codec/rate checks over the
//! resolved canonical formats. Nothing here writes a byte; a failure
//! leaves the destination and the staged temp untouched.

use std::collections::BTreeMap;
use synvelis_player::lowering::frozen_lane_track;

use synvelis_project::{
    PluginStateEvidence, PluginStateOutcome, ProcessorBinding, ProcessorId, SourceId, SourceState,
    StateQualityPolicy,
};

use crate::error::PreflightError;
use crate::prepare::OpenedSource;
use crate::snapshot::RenderSnapshot;
use crate::spec::{ExportRequest, PluginStateEvidenceRecipe};
use ruviform_audio_core::AudioFormat;

/// Static checks needing no decoder: range geometry, tail
/// classification, destination policy and backend capability.
///
/// # Errors
/// The first [`PreflightError`] encountered, in the contract order.
pub fn preflight_static(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
) -> Result<(), PreflightError> {
    preflight_profile(
        snapshot,
        request,
        &crate::delivery::DeliveryRecipe::default(),
        true,
    )
}

pub(crate) fn preflight_detached(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
) -> Result<(), PreflightError> {
    preflight_profile(
        snapshot,
        request,
        &crate::delivery::DeliveryRecipe::default(),
        false,
    )
}

fn preflight_profile(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    recipe: &crate::delivery::DeliveryRecipe,
    filesystem_output: bool,
) -> Result<(), PreflightError> {
    // Request magnitudes must stay inside what the pipeline can
    // honestly allocate — an unbounded block or delay line aborts the
    // allocator rather than producing a typed failure. `1<<20` frames
    // matches the render compiler's own delay bound.
    const MAX_FRAMES: u64 = 1 << 20;
    if request.engine.sample_rate == 0 || request.range_end <= request.range_start {
        return Err(PreflightError::InvalidRange {
            detail: "range must be non-empty at a non-zero engine rate".into(),
        });
    }
    let tail = request.tail.ok_or(PreflightError::UnknownTail)?.frames();
    if filesystem_output && request.destination.exists() && !request.replace_existing {
        return Err(PreflightError::DestinationConflict {
            path: request.destination.clone(),
        });
    }
    let caps = ruviform_io_wav::wav_capabilities();
    if !caps.sample_formats.contains(&request.wire_format) {
        return Err(PreflightError::InsufficientCapability {
            detail: format!("wire format {:?} is not WAV-encodable", request.wire_format),
        });
    }
    let channels = usize::from(request.engine.channels);
    // The L2 slice ships mono/stereo masters — anything else is an
    // unsupported output shape, not a silent stereo coercion.
    if !(1..=2).contains(&channels) {
        return Err(PreflightError::InsufficientCapability {
            detail: format!("{channels}-channel master unsupported"),
        });
    }
    if request.max_block == 0 || u64::from(request.max_block) > MAX_FRAMES {
        return Err(PreflightError::InvalidRange {
            detail: format!("max_block {} out of 1..={MAX_FRAMES}", request.max_block),
        });
    }
    if let Some(ins) = request
        .inserts
        .iter()
        .find(|i| i.tail_frames().max(i.declared_latency()) > MAX_FRAMES)
    {
        return Err(PreflightError::InvalidRange {
            detail: format!("insert {ins:?} exceeds the {MAX_FRAMES}-frame bound"),
        });
    }
    // Delays are serial effects, not PDC. Even an estimate cannot
    // discard a known part of the chain's audible output.
    let required = request
        .inserts
        .iter()
        .try_fold(0_u64, |n, insert| n.checked_add(insert.tail_frames()))
        .ok_or_else(|| PreflightError::InvalidRange {
            detail: "insert tail length overflow".into(),
        })?;
    if tail < required {
        return Err(PreflightError::InvalidRange {
            detail: format!(
                "declared tail {tail} frames is shorter than the {required}-frame insert tail"
            ),
        });
    }
    recipe.plan(request)?;
    preflight_plugin_state(request, snapshot.project.routing.processors.len() as u64)?;
    // The active frozen binding, not its muted/replaced clips, owns the
    // signal. The immutable derived bytes are verified during prepare.
    for binding in snapshot.project.frozen_tracks.values() {
        binding
            .validate_for(&snapshot.project)
            .map_err(|e| PreflightError::RoutingLowering {
                fault: synvelis_project::RoutingFault::InvalidRouting,
                detail: e.to_string(),
            })?;
    }
    // Source registration + verification gates — Missing Source and
    // Unverified Source are preflight failures, never silent skips.
    for clip in snapshot.project.clips.values() {
        if clip.muted || frozen_lane_track(&snapshot.project, clip.lane_id).is_some() {
            continue;
        }
        let source =
            snapshot
                .project
                .sources
                .get(&clip.source_id)
                .ok_or(PreflightError::MissingSource {
                    clip_id: clip.id,
                    source_id: clip.source_id,
                })?;
        if source.state < SourceState::Verified {
            return Err(PreflightError::UnverifiedSource {
                source_id: clip.source_id,
                state: format!("{:?}", source.state),
            });
        }
        if !snapshot.project.assets.contains_key(&source.asset_id) {
            return Err(PreflightError::MissingAsset {
                asset_id: source.asset_id,
            });
        }
    }
    Ok(())
}

/// Evidence-aware variant of [`preflight_static`]: the same static
/// checks plus the per-processor plugin-state evidence gate carried
/// beside the request — the companion-input shape
/// [`crate::export::export_with_plugin_state_evidence`] uses so
/// [`ExportRequest`]'s public fields stay frozen.
///
/// `plugin_state` and [`ExportRequest::plugin_state`] are mutually
/// exclusive: one call carries exactly one plugin-state quality
/// model, so the aggregate legacy summary and the per-processor
/// records can never disagree inside a single export.
///
/// # Errors
/// The first [`PreflightError`] encountered, in the contract order —
/// an ambiguous plugin-state input is refused before any other check.
pub fn preflight_static_with_plugin_state_evidence(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    plugin_state: Option<&PluginStateEvidenceRecipe>,
) -> Result<(), PreflightError> {
    preflight_delivery(
        snapshot,
        request,
        plugin_state,
        &crate::delivery::DeliveryRecipe::default(),
    )
}

pub(crate) fn preflight_delivery(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    plugin_state: Option<&PluginStateEvidenceRecipe>,
    recipe: &crate::delivery::DeliveryRecipe,
) -> Result<(), PreflightError> {
    if plugin_state.is_some() && request.plugin_state.is_some() {
        return Err(PreflightError::PluginStateQuality {
            detail: "plugin-state evidence recipe cannot be combined with \
                     the legacy plugin_state recipe"
                .into(),
        });
    }
    preflight_profile(snapshot, request, recipe, true)?;
    let Some(recipe) = plugin_state else {
        return Ok(());
    };
    preflight_plugin_state_evidence(snapshot, recipe)
}

/// TIM-04 plugin-state recipe gate (legacy aggregate contract):
/// `Strict` demands exact-eligible evidence covering exactly the
/// project's processors; degraded, missing, inconsistent, or
/// coverage-mismatched evidence refuses the export before any output
/// byte exists. `Standard` passes — the receipt records the evidence
/// verbatim.
fn preflight_plugin_state(
    request: &ExportRequest,
    expected_processors: u64,
) -> Result<(), PreflightError> {
    let Some(recipe) = &request.plugin_state else {
        return Ok(());
    };
    if recipe.policy == StateQualityPolicy::Strict
        && !recipe
            .evidence
            .exact_eligible_for_processors(expected_processors)
    {
        return Err(PreflightError::PluginStateQuality {
            detail: format!(
                concat!(
                    "strict offline recipe but plugin state evidence is not exact coverage ",
                    "(evidence: {} processors, {} exact, {} degraded, {} unsupported, ",
                    "{} failed; project processors: {})"
                ),
                recipe.evidence.processors,
                recipe.evidence.exact,
                recipe.evidence.degraded,
                recipe.evidence.unsupported,
                recipe.evidence.failed,
                expected_processors,
            ),
        });
    }
    Ok(())
}

/// TIM-04 per-processor plugin-state evidence gate: `Strict` demands
/// store-admitted evidence covering exactly the rendered project's
/// processors — one record per processor, exact capture quality,
/// exact external dependency evidence, a capture-time binding
/// identity that still matches the project's authored plugin ref, and
/// a capture project revision equal to the rendered snapshot's.
/// Admission ([`PluginStateEvidenceRecipe::admission`] matching the
/// recipe's records and manifest digest) is what proves the manifest
/// bytes and every captured blob were read back from a
/// [`synvelis_project::PluginStateStore`] and verified — caller-
/// asserted recipes (`from_save_receipt`, `from_manifest`, struct
/// literals) carry `admission: None` and can never mint verified
/// exactness. Degraded, missing, duplicated, stale, unadmitted or
/// coverage-mismatched evidence refuses the export before any output
/// byte exists. `Standard` passes — the receipt records the evidence
/// verbatim.
fn preflight_plugin_state_evidence(
    snapshot: &RenderSnapshot,
    recipe: &PluginStateEvidenceRecipe,
) -> Result<(), PreflightError> {
    if recipe.policy != StateQualityPolicy::Strict {
        return Ok(());
    }
    // Verified exactness requires store admission: only evidence the
    // manifest+blob boundary verified can support an exact offline
    // claim, and a transplanted token fails `matches` because it is
    // bound to the exact records/digest it admitted.
    let admitted = recipe
        .admission
        .as_ref()
        .is_some_and(|admission| admission.matches(recipe));
    if !admitted {
        return Err(PreflightError::PluginStateQuality {
            detail: "strict offline recipe but plugin state evidence lacks \
                     store admission — manifest and blob integrity are unverified"
                .into(),
        });
    }
    let seen = index_evidence_records(snapshot, recipe)?;
    for processor in snapshot.project.routing.processors.values() {
        let Some(&record) = seen.get(&processor.id) else {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    "strict offline recipe but plugin state evidence lacks processor {}",
                    processor.id
                ),
            });
        };
        if !record.exact_eligible() {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    "strict offline recipe but plugin state evidence for {} is not exact ({})",
                    processor.id,
                    evidence_defect(record),
                ),
            });
        }
        let Some(binding) = &record.binding else {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    "strict offline recipe but plugin state evidence for {} carries no capture-time binding",
                    processor.id
                ),
            });
        };
        let ProcessorBinding::Resolved(plugin) = &processor.binding else {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    "strict offline recipe but project processor {} binding is unresolved",
                    processor.id
                ),
            });
        };
        if binding.descriptor != plugin.descriptor
            || binding.version != plugin.version
            || binding.capability_revision != plugin.capability_revision
        {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    concat!(
                        "strict offline recipe but plugin state evidence binding ",
                        "{}@{}#{} for {} != project {}@{}#{}"
                    ),
                    binding.descriptor,
                    binding.version,
                    binding.capability_revision,
                    processor.id,
                    plugin.descriptor,
                    plugin.version,
                    plugin.capability_revision,
                ),
            });
        }
    }
    Ok(())
}

/// Record-side Strict checks: no duplicate `processor_id`, every
/// record's `project_revision` equal to the rendered snapshot's live
/// revision, and no record naming a processor the project does not
/// have. Returns the records indexed by processor id for the
/// coverage pass.
fn index_evidence_records<'a>(
    snapshot: &RenderSnapshot,
    recipe: &'a PluginStateEvidenceRecipe,
) -> Result<BTreeMap<ProcessorId, &'a PluginStateEvidence>, PreflightError> {
    let expected_revision = snapshot.ids.live_revision.0;
    let mut seen = BTreeMap::new();
    for record in &recipe.records {
        if seen.insert(record.processor_id, record).is_some() {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    "strict offline recipe but plugin state evidence duplicates processor {}",
                    record.processor_id
                ),
            });
        }
        if record.project_revision != expected_revision {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    concat!(
                        "strict offline recipe but plugin state evidence for {} ",
                        "was captured at project revision {} != rendered revision {}"
                    ),
                    record.processor_id, record.project_revision, expected_revision,
                ),
            });
        }
        if !snapshot
            .project
            .routing
            .processors
            .contains_key(&record.processor_id)
        {
            return Err(PreflightError::PluginStateQuality {
                detail: format!(
                    "strict offline recipe but plugin state evidence names processor {} absent from the project",
                    record.processor_id
                ),
            });
        }
    }
    Ok(seen)
}

/// Why one evidence record cannot support an exact offline claim —
/// the typed outcome class plus the dependency-evidence reason when
/// the capture itself was exact-eligible.
fn evidence_defect(record: &PluginStateEvidence) -> String {
    match &record.outcome {
        PluginStateOutcome::Captured { quality, .. } if !quality.exact_eligible() => {
            format!("captured at {quality:?}, not exact-eligible")
        }
        PluginStateOutcome::Captured { .. } => {
            record.external_dependencies.non_exact_reason().map_or_else(
                || "not exact-eligible".to_owned(),
                |reason| format!("external dependencies not exact: {reason:?}"),
            )
        }
        PluginStateOutcome::Unsupported => "plugin does not support state".to_owned(),
        PluginStateOutcome::Failed { kind } => format!("capture failed: {kind:?}"),
    }
}

/// Canonical-format checks: the source rate must equal the engine
/// rate — implicit resampling is forbidden, and a mismatched source is
/// a preflight failure, not a skipped clip. The PCM codec gate runs
/// earlier, inside [`crate::prepare::open_sources`] before the reader
/// is built, and [`crate::export`] maps it to
/// [`PreflightError::UnsupportedCodec`] — non-PCM sources can never
/// reach this pass.
///
/// `opened` maps every source that [`crate::prepare::open_sources`]
/// verified and opened; clips referencing sources outside it were
/// already rejected by [`preflight_static`].
///
/// # Errors
/// [`PreflightError::UnsupportedCodec`] on the first violation.
pub fn preflight_canonical(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    opened: &BTreeMap<SourceId, OpenedSource>,
) -> Result<(), PreflightError> {
    for clip in snapshot.project.clips.values() {
        if clip.muted || frozen_lane_track(&snapshot.project, clip.lane_id).is_some() {
            continue;
        }
        let Some(open) = opened.get(&clip.source_id) else {
            continue; // already rejected in preflight_static
        };
        if open.canonical.sample_rate.get() != request.engine.sample_rate {
            return Err(PreflightError::UnsupportedCodec {
                source_id: clip.source_id,
                detail: format!(
                    "source rate {} != engine rate {}",
                    open.canonical.sample_rate.get(),
                    request.engine.sample_rate
                ),
            });
        }
    }
    Ok(())
}

/// The canonical-format lookup `lowering` consumes: `None` only for
/// sources that failed resolution (their clips are already rejected).
#[must_use]
pub fn canonical_of(
    opened: &BTreeMap<SourceId, OpenedSource>,
    source_id: SourceId,
) -> Option<AudioFormat> {
    opened.get(&source_id).map(|o| o.canonical)
}
