//! Operator-supplied stdin only. The output describes a placement against
//! the loaded bundle snapshot, not a file grant or an import/apply token.

use std::{io::Read, num::NonZeroU32};

use serde_json::{Value, json};
use synvelis_project::smf::{
    native_import::{
        NativeSmfPrepareError, NativeSmfPreparedPlacement, NativeSmfProjectIntent,
        NativeSmfProjectOrigin, NativeSmfProjectPlan, NativeSmfProjectPlanError,
    },
    native_preview::{NativeSmfFramePosition, NativeSmfSelection},
};
use synvelis_project::{
    MediaTimeValue, MusicalTick, ProjectController, SnapshotCancel, SnapshotResolver,
};

use crate::{
    args::Command,
    commands::{CommandResult, result},
    envelope::{CliEnvelope, EnvelopeStatus},
    error::CliError,
};

pub(super) fn command(
    selection: Option<&str>,
    origin: Option<&str>,
    sample_rate: Option<&str>,
) -> Result<Command, CliError> {
    let selection = match selection {
        Some("sync") => NativeSmfSelection::Synchronous,
        Some(s) if let Some(n) = s.strip_prefix("track:").and_then(|v| v.parse().ok()) => {
            NativeSmfSelection::Independent(n)
        }
        _ => {
            return Err(CliError::Usage(
                "use --selection sync or track:N (zero-based)".into(),
            ));
        }
    };
    let invalid = || {
        CliError::Usage(
            "use --origin musical:TICK or absolute:VALUE:NUM:DEN (NUM/DEN seconds per unit)".into(),
        )
    };
    let text = origin.ok_or_else(invalid)?;
    let origin = if let Some(tick) = text.strip_prefix("musical:") {
        NativeSmfProjectOrigin::Musical(MusicalTick::new(tick.parse().map_err(|_| invalid())?))
    } else {
        let mut parts = text
            .strip_prefix("absolute:")
            .ok_or_else(invalid)?
            .split(':');
        let value = parts
            .next()
            .and_then(|v| v.parse().ok())
            .ok_or_else(invalid)?;
        let num = parts
            .next()
            .and_then(|v| v.parse().ok())
            .ok_or_else(invalid)?;
        let den = parts
            .next()
            .and_then(|v| v.parse().ok())
            .ok_or_else(invalid)?;
        if parts.next().is_some() {
            return Err(invalid());
        }
        NativeSmfProjectOrigin::Absolute(
            MediaTimeValue::new(value, num, den).map_err(|_| invalid())?,
        )
    };
    let sample_rate = sample_rate
        .map(|rate| {
            rate.parse::<NonZeroU32>().map_err(|_| {
                CliError::Usage("--sample-rate must be a positive integer in Hz".into())
            })
        })
        .transpose()?;
    Ok(Command::PreviewNativeSmf {
        selection,
        origin,
        sample_rate,
    })
}

pub(super) fn preview(
    controller: &ProjectController,
    selection: NativeSmfSelection,
    origin: NativeSmfProjectOrigin,
    sample_rate: Option<NonZeroU32>,
    input: impl Read,
) -> Result<CommandResult, CliError> {
    let saved = controller
        .saved()
        .ok_or_else(|| CliError::Setup("no saved bundle basis".into()))?;
    if synvelis_project::snapshot_revision(&saved.head) != Some(saved.revision) {
        return Err(CliError::Setup(
            "bundle HEAD and snapshot revision disagree".into(),
        ));
    }
    let project_id = controller.live().project_id;
    let revision = controller.live_revision();
    let plan = NativeSmfProjectPlan::prepare_from_reader(
        controller,
        &SnapshotResolver::new(),
        NativeSmfProjectIntent {
            project_id,
            expected_revision: revision,
            selection,
            origin,
        },
        input,
        &SnapshotCancel::new(),
    )
    .map_err(|error| match &error {
        NativeSmfProjectPlanError::Read(_) | NativeSmfProjectPlanError::Snapshot(_) => {
            CliError::Setup(error.to_string())
        }
        NativeSmfProjectPlanError::Prepare(NativeSmfPrepareError::Preview(reason))
            if reason.is_unsupported_input() =>
        {
            CliError::Unsupported(error.to_string())
        }
        _ => CliError::InvalidInput(error.to_string()),
    })?;
    let source = plan.prepared();
    let selection = match source.selection() {
        NativeSmfSelection::Synchronous => json!({"kind": "synchronous"}),
        NativeSmfSelection::Independent(i) => json!({"kind": "independent", "track": i}),
    };
    let (end, placement) = match source.placement() {
        NativeSmfPreparedPlacement::Absolute(p) => (
            p.native_end,
            json!({
                "kind": "absolute", "anchor": p.placement.anchor, "extent": p.placement.extent,
            }),
        ),
        NativeSmfPreparedPlacement::Musical {
            anchor,
            project_ppqn,
            source_ppqn,
            native_end,
        } => (
            native_end,
            json!({"kind": "musical", "anchor_tick": anchor,
                "project_ppqn": project_ppqn.0, "source_ppqn": source_ppqn}),
        ),
    };
    let mut report = json!({
        "operation": "preview-native-smf", "project_id": project_id,
        "saved_head": saved.head, "saved_revision": saved.revision.0,
        "format": source.format(), "division_raw": source.division().to_raw(),
        "selection": selection, "native_end_tick": end.value(), "placement": placement,
        "original_bytes": source.original_bytes().len(), "original_digest": source.original_digest().to_string(),
    });
    if let Some(rate) = sample_rate {
        let NativeSmfPreparedPlacement::Absolute(placement) = source.placement() else {
            return Err(CliError::Unsupported(
                "a sample grid is supported only for absolute SMPTE SMF timing".into(),
            ));
        };
        let span = placement
            .frame_span(rate)
            .map_err(|error| CliError::InvalidInput(error.to_string()))?;
        report["sample_grid"] = json!({
            "sample_rate": rate.get(),
            "start": frame_json(span.start),
            "end": frame_json(span.end),
        });
    }
    let human = format!("Native SMF preview only (no import or playback):\n{report:#}\n");
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.project_revision = Some(revision.0);
    envelope.result = Some(report);
    Ok(result(envelope, 0, Some(human)))
}

fn frame_json(position: NativeSmfFramePosition) -> Value {
    json!({
        "frame": position.frame,
        "fraction_numerator": position.fraction_numerator,
        "fraction_denominator": position.fraction_denominator,
    })
}
