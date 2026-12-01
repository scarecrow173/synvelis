use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::apply::{
    entity,
    plan::{PlannedWrite, preflight_assets},
};
use crate::diff::{ChangeId, ChangeKind, ObjectKind, SemanticChange, SemanticObjectRef};
use crate::{
    BlobProbe, CounterIdGenerator, Error, IdGenerator, Operation, Project, SnapshotCancel,
};

use super::{
    ConflictFieldPreview, ConflictSelection, MergeConflict, MergeInput, ResolveIntent,
    ResolveOutcome, ResolveUnsupported, ResolvedMerge, check_cancel, failed, side_index, subject,
};

const REMOVAL: ResolveOutcome = ResolveOutcome::Unsupported(ResolveUnsupported::Removal);
const UNSUPPORTED: ResolveOutcome = ResolveOutcome::Unsupported(ResolveUnsupported::WriteSurface);

pub(super) struct ResolutionOp<'a> {
    writes: Vec<PlannedWrite>,
    assets: Option<&'a dyn BlobProbe>,
}

impl Operation for ResolutionOp<'_> {
    fn validate(&self, _: &Project) -> Result<(), Error> {
        Ok(())
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        self.stage(project, ids.peek(), true)?;
        if ids.peek() < project.id_watermark {
            ids.reseed(project.id_watermark);
        }
        Ok(())
    }
}

impl ResolutionOp<'_> {
    pub(super) fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    pub(super) fn stage(
        &self,
        project: &mut Project,
        watermark: u128,
        probe: bool,
    ) -> Result<(), Error> {
        let before = project.clone();
        before.validate_references()?;
        before.check_id_watermark()?;
        let watermark = watermark.max(before.id_watermark);
        for write in &self.writes {
            if write.change_kind == ChangeKind::Added {
                let unissued = write
                    .object
                    .stable_id
                    .rsplit_once('-')
                    .and_then(|(_, raw)| u128::from_str_radix(raw, 16).ok())
                    .is_some_and(|raw| raw >= watermark);
                if !unissued {
                    return Err(Error::Validation(
                        "merge addition uses an already issued ID".into(),
                    ));
                }
            }
        }
        let mut dry_ids = CounterIdGenerator::new(watermark);
        entity::write_all(project, &before, &self.writes, &mut dry_ids)?;
        for write in &self.writes {
            // Reject schema coercion and ignored unknown keys, including
            // values nested inside a user-supplied Manual field.
            let actual =
                entity::payload_for(project, project, &write.object, write.change_kind, false)
                    .map_err(|_| Error::Validation("unverifiable merge value".into()))?;
            if actual != write.payload {
                return Err(Error::Validation("merge value did not round-trip".into()));
            }
        }
        project.validate_references()?;
        project.id_watermark = dry_ids.peek();
        project.check_id_watermark()?;
        if probe {
            preflight_assets(&before, &self.writes, self.assets, project)
                .map_err(|_| Error::Validation("merge asset preflight failed".into()))?;
        }
        Ok(())
    }
}

pub(super) fn plan<'a>(
    resolved: &ResolvedMerge<'_>,
    live: &Project,
    intent: &ResolveIntent,
    assets: Option<&'a dyn BlobProbe>,
    cancel: &SnapshotCancel,
) -> Result<ResolutionOp<'a>, ResolveOutcome> {
    if resolved
        .plan
        .changes()
        .iter()
        .any(|row| row.kind == ChangeKind::Removed)
    {
        return Err(REMOVAL);
    }
    let mut builder = Builder {
        live,
        writes: BTreeMap::new(),
    };
    let base = resolved.input.base.projection.project();
    let theirs = resolved.input.theirs.projection.project();
    for chosen in resolved.plan.changes() {
        check_cancel(cancel)?;
        if chosen.side == super::MergeSide::Ours {
            continue;
        }
        let row = resolved.rows[&chosen.object][side_index(chosen.side)]
            .iter()
            .find(|row| row.id == chosen.id)
            .ok_or(ResolveOutcome::PlanUnavailable)?;
        if row.kind == ChangeKind::Added {
            builder.add(&row.object, theirs, row.id.clone())?;
        } else {
            verify_evidence(base, theirs, row)?;
            let fields = checked_paths(&row.object, [row])?;
            builder.patch(
                &row.object,
                &fields,
                FieldSource::Side(theirs),
                row.id.clone(),
            )?;
        }
    }
    let our_project = resolved.input.ours.projection.project();
    for conflict in resolved.conflicts() {
        check_cancel(cancel)?;
        let choice = &intent.selections[&conflict.index];
        if *choice == ConflictSelection::Ours {
            continue;
        }
        let object = subject(&conflict.conflict).ok_or(UNSUPPORTED)?;
        let [ours, their_rows] = &resolved.rows[object];
        let id = ours[0].id.clone();
        let is_present = |rows: &[SemanticChange]| rows[0].kind != ChangeKind::Removed;
        let source = match choice {
            ConflictSelection::Base => FieldSource::Side(base),
            ConflictSelection::Theirs if is_present(their_rows) => FieldSource::Side(theirs),
            ConflictSelection::Theirs => return Err(REMOVAL),
            ConflictSelection::Manual(values) => {
                if conflict.manual_fields.is_empty() {
                    return Err(UNSUPPORTED);
                }
                if !values.keys().eq(conflict.manual_fields.iter()) {
                    return Err(ResolveOutcome::InvalidIntent);
                }
                FieldSource::Manual(values)
            }
            ConflictSelection::Ours => unreachable!("Ours leaves the live conflict targets alone"),
        };
        if !is_present(ours) {
            // Reintroducing a deleted stable ID requires a resurrection
            // policy, not a new-entity write in the shared ID space.
            return Err(UNSUPPORTED);
        }
        let fields = match &conflict.conflict {
            MergeConflict::BothModified(_) => conflict_paths(object.kind, ours, their_rows)?,
            MergeConflict::DeleteVsModify(_) => checked_paths(object, ours)?,
            _ => return Err(UNSUPPORTED),
        };
        for row in ours {
            verify_evidence(base, our_project, row)?;
        }
        if is_present(their_rows) {
            for row in their_rows {
                verify_evidence(base, theirs, row)?;
            }
        }
        builder.patch(object, &fields, source, id)?;
    }
    Ok(ResolutionOp {
        writes: builder.finish()?,
        assets,
    })
}

fn verify_evidence(
    before: &Project,
    after: &Project,
    row: &SemanticChange,
) -> Result<(), ResolveOutcome> {
    let before = payload(before, &row.object)?;
    let after = payload(after, &row.object)?;
    if !row.evidence.fields.iter().all(|f| {
        at_path(&before, &f.field).unwrap_or(&Value::Null) == &f.before
            && at_path(&after, &f.field).unwrap_or(&Value::Null) == &f.after
    }) {
        return Err(UNSUPPORTED);
    }
    Ok(())
}

pub(super) fn conflict_paths<'a>(
    kind: ObjectKind,
    ours: &'a [SemanticChange],
    theirs: &'a [SemanticChange],
) -> Result<BTreeSet<&'a str>, ResolveOutcome> {
    let mut fields: BTreeSet<&str> = BTreeSet::new();
    for row in ours.iter().chain(theirs) {
        fields.extend(row_paths(kind, row)?);
    }
    // Copy a changed parent once instead of patching a child through a
    // competing scalar/variant replacement.
    Ok(fields
        .iter()
        .copied()
        .filter(|path| {
            !path
                .match_indices('.')
                .any(|(end, _)| fields.contains(&path[..end]))
        })
        .collect())
}

fn checked_paths<'a>(
    object: &SemanticObjectRef,
    rows: impl IntoIterator<Item = &'a SemanticChange>,
) -> Result<BTreeSet<&'a str>, ResolveOutcome> {
    let mut fields = BTreeSet::new();
    for row in rows {
        fields.extend(row_paths(object.kind, row)?);
    }
    Ok(fields)
}

fn row_paths(
    kind: ObjectKind,
    row: &SemanticChange,
) -> Result<impl Iterator<Item = &str>, ResolveOutcome> {
    let allowed = |path: &str| {
        let top = path.split('.').next().unwrap_or(path);
        if !matches!(
            row.kind,
            ChangeKind::Modified | ChangeKind::Moved | ChangeKind::Replaced | ChangeKind::Reordered
        ) || top == "id"
            || top.is_empty()
        {
            return false;
        }
        match kind {
            ObjectKind::Project => path == "name",
            ObjectKind::Track => {
                top == "name" || row.kind == ChangeKind::Reordered && path == "lane_ids"
            }
            ObjectKind::Lane => {
                top != "track_id"
                    && (top != "clip_ids"
                        || row.kind == ChangeKind::Reordered && path == "clip_ids")
            }
            ObjectKind::Clip => top != "lane_id",
            ObjectKind::Note => top != "clip",
            ObjectKind::Asset | ObjectKind::MediaSource => true,
            ObjectKind::MidiSource => top != "notes",
            _ => false,
        }
    };
    if row.evidence.fields.is_empty() || !row.evidence.fields.iter().all(|f| allowed(&f.field)) {
        return Err(UNSUPPORTED);
    }
    Ok(row.evidence.fields.iter().map(|f| f.field.as_str()))
}

#[derive(Clone, Copy)]
enum FieldSource<'a> {
    Side(&'a Project),
    Manual(&'a BTreeMap<String, Value>),
}

struct Builder<'a> {
    live: &'a Project,
    writes: BTreeMap<SemanticObjectRef, PlannedWrite>,
}

impl Builder<'_> {
    fn add(
        &mut self,
        object: &SemanticObjectRef,
        source: &Project,
        id: ChangeId,
    ) -> Result<(), ResolveOutcome> {
        let field = match object.kind {
            ObjectKind::Track => Some("lane_ids"),
            ObjectKind::MidiSource => Some("notes"),
            ObjectKind::Note | ObjectKind::Asset | ObjectKind::MediaSource => None,
            _ => return Err(UNSUPPORTED),
        };
        let payload = entity::entity_value(source, object)
            .map_err(|_| failed())?
            .ok_or_else(failed)?;
        if let Some(field) = field
            && !payload.get(field).is_some_and(|v| match v {
                Value::Array(values) => values.is_empty(),
                Value::Object(values) => values.is_empty(),
                _ => false,
            })
        {
            return Err(UNSUPPORTED);
        }
        self.writes.insert(
            object.clone(),
            PlannedWrite {
                object: object.clone(),
                change_id: id,
                change_kind: ChangeKind::Added,
                payload,
            },
        );
        Ok(())
    }

    fn patch(
        &mut self,
        object: &SemanticObjectRef,
        fields: &BTreeSet<&str>,
        source: FieldSource<'_>,
        id: ChangeId,
    ) -> Result<(), ResolveOutcome> {
        let endpoint = match &source {
            FieldSource::Side(project) => Some(payload(project, object)?),
            FieldSource::Manual(_) => None,
        };
        let write = match self.writes.entry(object.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(PlannedWrite {
                object: object.clone(),
                change_id: id,
                change_kind: ChangeKind::Modified,
                payload: payload(self.live, object)?,
            }),
        };
        for path in fields {
            let selected = match (&source, &endpoint) {
                (FieldSource::Manual(values), _) => values.get(*path),
                (FieldSource::Side(_), Some(endpoint)) => at_path(endpoint, path),
                _ => unreachable!("endpoint supplied for side choice"),
            };
            if matches!(
                (object.kind, *path),
                (ObjectKind::Track, "lane_ids") | (ObjectKind::Lane, "clip_ids")
            ) && !same_members(at_path(&write.payload, path), selected)
            {
                return Err(UNSUPPORTED);
            }
            patch_path(&mut write.payload, path, selected)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<Vec<PlannedWrite>, ResolveOutcome> {
        self.writes
            .into_values()
            .filter_map(|write| {
                if write.change_kind == ChangeKind::Added {
                    return Some(Ok(write));
                }
                match payload(self.live, &write.object) {
                    Ok(original) if original == write.payload => None,
                    Ok(_) => Some(Ok(write)),
                    Err(err) => Some(Err(err)),
                }
            })
            .collect()
    }
}

fn same_members(before: Option<&Value>, after: Option<&Value>) -> bool {
    let (Some(Value::Array(before)), Some(Value::Array(after))) = (before, after) else {
        return false;
    };
    let keys = |items: &[Value]| -> Option<BTreeSet<String>> {
        items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect()
    };
    before.len() == after.len()
        && keys(before).is_some_and(|before_keys| {
            before_keys.len() == before.len()
                && keys(after).is_some_and(|after_keys| before_keys == after_keys)
        })
}

fn payload(project: &Project, object: &SemanticObjectRef) -> Result<Value, ResolveOutcome> {
    // Reordered mode reads the full persisted payload without removing the
    // membership fields: the patch explicitly selects only known paths.
    entity::payload_for(project, project, object, ChangeKind::Reordered, false)
        .map_err(|_| failed())
}

pub(super) fn preview(
    input: &MergeInput<'_>,
    object: &SemanticObjectRef,
    fields: &[String],
) -> Result<Vec<ConflictFieldPreview>, ResolveOutcome> {
    let values = [
        payload(input.base.projection.project(), object)?,
        payload(input.ours.projection.project(), object)?,
        payload(input.theirs.projection.project(), object)?,
    ];
    Ok(fields
        .iter()
        .map(|field| ConflictFieldPreview {
            field: field.clone(),
            values: [&values[0], &values[1], &values[2]].map(|v| at_path(v, field).cloned()),
        })
        .collect())
}

fn at_path<'a>(mut value: &'a Value, path: &str) -> Option<&'a Value> {
    for key in path.split('.') {
        // Only object keys are supported; numeric array paths are not.
        value = value.as_object()?.get(key)?;
    }
    Some(value)
}

fn patch_path(
    value: &mut Value,
    path: &str,
    replacement: Option<&Value>,
) -> Result<(), ResolveOutcome> {
    let (parent, key) = path.rsplit_once('.').unwrap_or(("", path));
    let mut current = value;
    if !parent.is_empty() {
        for part in parent.split('.') {
            current = current
                .as_object_mut()
                .and_then(|object| object.get_mut(part))
                .ok_or(UNSUPPORTED)?;
        }
    }
    let target = current.as_object_mut().ok_or(UNSUPPORTED)?;
    if let Some(replacement) = replacement {
        target.insert(key.to_owned(), replacement.clone());
    } else {
        target.remove(key);
    }
    Ok(())
}
