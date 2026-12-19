//! Scope → owned-object-set derivation for Creative Branches
//! (synvelis#278, CB-01).
//!
//! [`scope_objects`] is the single model-level authority for "which
//! semantic objects does this scope own". It is used for scope
//! fingerprints (render-reuse / adopt staleness identity), fork-time
//! conflict detection, persisted-state validation, and adopt-time
//! transplant planning. Domain payloads never enter the scope
//! declaration — only typed identity and masks do.
//!
//! Comping entities are owned by their scope for
//! fingerprint/validation purposes and materialize through the apply
//! surface since CB-02 (synvelis#279) — `TakeUsage` adopt writes
//! `TakeGroup`/`Comp`/`CompRegion`/`CompTransition` entities while
//! raw takes and sources stay shared.

use std::collections::BTreeSet;

use serde_json::Value;

use super::types::{
    ArrangementDomainMask, ProcessingRangeRef, StripDomainMask, StripField, TakeUsageTarget,
    VariantScope,
};
use crate::{
    Error, Project,
    apply::entity,
    control::{ControlOwner, ParameterRole},
    diff::{ObjectKind, SemanticObjectRef},
    id::{
        ClipId, CompId, CompRegionId, CompTransitionId, ModulationSourceId, ParameterTargetId,
        ProcessorId, ProjectId, SemanticPortId, SendId, StripId, TakeGroupId, TrackId,
    },
    placement::{ClipExtent, ClipPlacement, TimeAnchor},
    range::MusicalRange,
    routing::{ConnectionKind, PortOwner, StripOwner},
    snapshot::ContentDigest,
    time::MusicalTick,
};

fn object(project_id: ProjectId, kind: ObjectKind, stable_id: String) -> SemanticObjectRef {
    SemanticObjectRef {
        project_id,
        kind,
        stable_id,
        lineage: None,
    }
}

// ---------------------------------------------------------------------------
// control closure
// ---------------------------------------------------------------------------

/// Collects every control entity reachable from `owners`: targets owned
/// by them, automation lanes on those targets, modulation sources owned
/// by them, and assignments touching any of the collected entities.
fn control_closure(
    project: &Project,
    owners: &BTreeSet<ControlOwner>,
    out: &mut BTreeSet<SemanticObjectRef>,
) {
    let mut target_ids: BTreeSet<ParameterTargetId> = BTreeSet::new();
    let mut source_ids: BTreeSet<ModulationSourceId> = BTreeSet::new();
    for target in project.control.targets.values() {
        if owners.contains(&target.owner) {
            target_ids.insert(target.id);
            out.insert(object(
                project.project_id,
                ObjectKind::ParameterTarget,
                target.id.to_tagged(),
            ));
        }
    }
    for lane in project.control.lanes.values() {
        if target_ids.contains(&lane.target) {
            out.insert(object(
                project.project_id,
                ObjectKind::AutomationLane,
                lane.id.to_tagged(),
            ));
        }
    }
    for source in project.control.sources.values() {
        if owners.contains(&source.owner) {
            source_ids.insert(source.id);
            out.insert(object(
                project.project_id,
                ObjectKind::ModulationSource,
                source.id.to_tagged(),
            ));
        }
    }
    for assignment in project.control.assignments.values() {
        if target_ids.contains(&assignment.target)
            || assignment
                .depth_source
                .is_some_and(|d| target_ids.contains(&d))
            || source_ids.contains(&assignment.source)
        {
            out.insert(object(
                project.project_id,
                ObjectKind::ModulationAssignment,
                assignment.id.to_tagged(),
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// scope objects
// ---------------------------------------------------------------------------

/// The owned object set of `scope` inside `project`, in deterministic
/// `(kind, stable_id)` order.
///
/// # Errors
/// [`Error::NotFound`]/[`Error::Validation`] when the scope's root
/// references do not resolve or a [`VariantScope::MidiClip`] shares
/// an editable source with another clip (ambiguous ownership).
pub fn scope_objects(
    project: &Project,
    scope: &VariantScope,
) -> Result<BTreeSet<SemanticObjectRef>, Error> {
    let mut out = BTreeSet::new();
    match scope {
        VariantScope::AudioClip { clip } => audio_clip_objects(project, *clip, &mut out)?,
        VariantScope::TakeUsage { target } => take_usage_objects(project, target, &mut out)?,
        VariantScope::MidiClip { clip } => midi_clip_objects(project, *clip, &mut out)?,
        VariantScope::InstrumentSlot { processor } => {
            if !project.routing.processors.contains_key(processor) {
                return Err(Error::NotFound(format!("processor {processor}")));
            }
            processor_objects(project, *processor, &mut out);
        }
        VariantScope::ProcessingRange { range } => {
            processing_range_objects(project, range, &mut out)?;
        }
        VariantScope::StripFields { strip, fields } => {
            strip_fields_objects(project, *strip, fields, &mut out)?;
        }
        VariantScope::Arrangement {
            tracks,
            time,
            fields,
        } => {
            arrangement_objects(project, tracks, time, *fields, &mut out)?;
        }
    }
    Ok(out)
}

/// One audio clip plus its clip-local notes and clip-owned control
/// closure.
fn audio_clip_objects(
    project: &Project,
    clip: ClipId,
    out: &mut BTreeSet<SemanticObjectRef>,
) -> Result<(), Error> {
    let pid = project.project_id;
    if !project.clips.contains_key(&clip) {
        return Err(Error::NotFound(format!("clip {clip}")));
    }
    out.insert(object(pid, ObjectKind::Clip, clip.to_tagged()));
    for note in project.notes.values().filter(|n| n.clip == clip) {
        out.insert(object(pid, ObjectKind::Note, note.id.to_tagged()));
    }
    let mut owners = BTreeSet::new();
    owners.insert(ControlOwner::Clip(clip));
    control_closure(project, &owners, out);
    Ok(())
}

/// One take group plus its comps, regions and transitions. Takes and
/// sources stay shared raw material — never scoped.
fn take_usage_objects(
    project: &Project,
    target: &TakeUsageTarget,
    out: &mut BTreeSet<SemanticObjectRef>,
) -> Result<(), Error> {
    let pid = project.project_id;
    let group = project
        .comp
        .take_groups
        .get(&target.take_group)
        .ok_or_else(|| Error::NotFound(format!("take group {}", target.take_group)))?;
    out.insert(object(pid, ObjectKind::TakeGroup, group.id.to_tagged()));
    for comp in project
        .comp
        .comps
        .values()
        .filter(|c| c.take_group_id == target.take_group)
    {
        out.insert(object(pid, ObjectKind::Comp, comp.id.to_tagged()));
        for region in project
            .comp
            .regions
            .values()
            .filter(|r| r.comp_id == comp.id)
        {
            out.insert(object(pid, ObjectKind::CompRegion, region.id.to_tagged()));
        }
        for transition in project
            .comp
            .transitions
            .values()
            .filter(|t| t.comp_id == comp.id)
        {
            out.insert(object(
                pid,
                ObjectKind::CompTransition,
                transition.id.to_tagged(),
            ));
        }
    }
    Ok(())
}

/// One MIDI clip plus its clip-local notes and control closure. An
/// exclusive source retains its legacy scope. A shared SMF original is
/// read-only context, so the candidate can own only its clip's authored
/// velocity overlay. Shared editable sources still fail closed.
fn midi_clip_objects(
    project: &Project,
    clip: ClipId,
    out: &mut BTreeSet<SemanticObjectRef>,
) -> Result<(), Error> {
    let pid = project.project_id;
    let clip_entity = project
        .clips
        .get(&clip)
        .ok_or_else(|| Error::NotFound(format!("clip {clip}")))?;
    out.insert(object(pid, ObjectKind::Clip, clip.to_tagged()));
    let native_smf = project
        .smf_documents
        .get(&clip_entity.source_id)
        .is_some_and(|document| document.provenance.is_some());
    if native_smf {
        out.insert(object(pid, ObjectKind::SmfClipVelocity, clip.to_tagged()));
    }
    if let Some(source) = project.midi_sources.get(&clip_entity.source_id) {
        let shared = project
            .clips
            .values()
            .any(|c| c.id != clip && c.source_id == clip_entity.source_id);
        if shared && !native_smf {
            return Err(Error::Validation(format!(
                "midi source {} is shared with another clip",
                clip_entity.source_id
            )));
        }
        if !shared {
            out.insert(object(
                pid,
                ObjectKind::MidiSource,
                clip_entity.source_id.to_tagged(),
            ));
            for note in source.notes.values() {
                out.insert(object(pid, ObjectKind::MidiNote, note.id.to_tagged()));
            }
        }
    }
    for note in project.notes.values().filter(|n| n.clip == clip) {
        out.insert(object(pid, ObjectKind::Note, note.id.to_tagged()));
    }
    let mut owners = BTreeSet::new();
    owners.insert(ControlOwner::Clip(clip));
    control_closure(project, &owners, out);
    Ok(())
}

/// A contiguous processor range: every processor in `start..=end`,
/// their ports and control closures, plus connections wholly inside
/// the range (boundary connections stay shared).
fn processing_range_objects(
    project: &Project,
    range: &ProcessingRangeRef,
    out: &mut BTreeSet<SemanticObjectRef>,
) -> Result<(), Error> {
    let pid = project.project_id;
    for processor in range_processors(project, range)? {
        processor_objects(project, processor, out);
    }
    let owned_ports: BTreeSet<SemanticPortId> = out
        .iter()
        .filter(|o| o.kind == ObjectKind::SemanticPort)
        .filter_map(|o| SemanticPortId::from_tagged(&o.stable_id).ok())
        .collect();
    for conn in project.routing.connections.values() {
        if owned_ports.contains(&conn.source) && owned_ports.contains(&conn.destination) {
            out.insert(object(
                pid,
                ObjectKind::RoutingConnection,
                conn.id.to_tagged(),
            ));
        }
    }
    Ok(())
}

/// Maps a strip channel [`ParameterRole`] to the [`StripField`]
/// family it belongs to — the single role→field mapping shared by
/// scope derivation ([`strip_fields_objects`]) and the candidate
/// edit gate (`check_strip_fields_op_targets`). `None` for
/// non-channel roles: a strip-owned `Generic`/`ProcessorParam`
/// target is never a scope object under any mask.
pub(crate) fn strip_channel_field(role: ParameterRole) -> Option<StripField> {
    match role {
        ParameterRole::Fader => Some(StripField::Fader),
        ParameterRole::Pan => Some(StripField::Pan),
        ParameterRole::Mute => Some(StripField::Mute),
        ParameterRole::Solo => Some(StripField::Solo),
        _ => None,
    }
}

/// Selected field families of one channel strip: the strip entity,
/// optionally its whole insert chain, and the channel-field control
/// closure filtered by the declared mask.
fn strip_fields_objects(
    project: &Project,
    strip: StripId,
    fields: &StripDomainMask,
    out: &mut BTreeSet<SemanticObjectRef>,
) -> Result<(), Error> {
    let pid = project.project_id;
    let strip_entity = project
        .routing
        .strips
        .get(&strip)
        .ok_or_else(|| Error::NotFound(format!("strip {strip}")))?;
    out.insert(object(pid, ObjectKind::Strip, strip.to_tagged()));
    if fields.owns(StripField::Inserts) {
        let chain = project
            .routing
            .chains
            .get(&strip_entity.chain)
            .ok_or_else(|| Error::NotFound(format!("chain {}", strip_entity.chain)))?;
        // The chain entity itself is scope-owned under `Inserts`:
        // its `processors` list is the only carrier of DSP order, so
        // owning it makes a live-side reorder move the scope digest
        // (typed `StaleScope` at adopt) instead of surfacing as an
        // undetectable positional merge. Adopt never transplants the
        // list — `protected_fields` resets it — membership materializes
        // per-processor through the ordinary reconcile path.
        out.insert(object(
            pid,
            ObjectKind::ProcessorChain,
            chain.id.to_tagged(),
        ));
        for processor in &chain.processors {
            processor_objects(project, *processor, out);
        }
        // Connections wholly inside the insert chain are owned;
        // chain-boundary connections stay shared.
        let chain_ports: BTreeSet<SemanticPortId> = out
            .iter()
            .filter(|o| o.kind == ObjectKind::SemanticPort)
            .filter_map(|o| SemanticPortId::from_tagged(&o.stable_id).ok())
            .collect();
        for conn in project.routing.connections.values() {
            if chain_ports.contains(&conn.source) && chain_ports.contains(&conn.destination) {
                out.insert(object(
                    pid,
                    ObjectKind::RoutingConnection,
                    conn.id.to_tagged(),
                ));
            }
        }
    }
    // Routing fields (synvelis#550): source-side owned connections,
    // send configs and send-owned channel targets — see
    // `strip_routing_objects`.
    let scoped_procs: BTreeSet<ProcessorId> = out
        .iter()
        .filter(|o| o.kind == ObjectKind::Processor)
        .filter_map(|o| ProcessorId::from_tagged(&o.stable_id).ok())
        .collect();
    // Channel-field control closure: the matching singleton roles on
    // the strip, filtered by the declared mask.
    let mut target_ids: BTreeSet<ParameterTargetId> = BTreeSet::new();
    for target in project.control.targets.values() {
        if target.owner != ControlOwner::Strip(strip) {
            continue;
        }
        let Some(field) = strip_channel_field(target.role) else {
            continue;
        };
        if fields.owns(field) {
            target_ids.insert(target.id);
            out.insert(object(
                pid,
                ObjectKind::ParameterTarget,
                target.id.to_tagged(),
            ));
        }
    }
    let owned_sends =
        strip_routing_objects(project, strip, fields, &scoped_procs, &mut target_ids, out);
    for lane in project.control.lanes.values() {
        if target_ids.contains(&lane.target) {
            out.insert(object(pid, ObjectKind::AutomationLane, lane.id.to_tagged()));
        }
    }
    let mut source_ids: BTreeSet<ModulationSourceId> = BTreeSet::new();
    for source in project.control.sources.values() {
        let owned = source.owner == ControlOwner::Strip(strip)
            || matches!(
                source.owner,
                ControlOwner::Send(send_id)
                    if fields.owns(StripField::Sends) && owned_sends.contains(&send_id)
            );
        if owned {
            source_ids.insert(source.id);
            out.insert(object(
                pid,
                ObjectKind::ModulationSource,
                source.id.to_tagged(),
            ));
        }
    }
    strip_assignment_objects(project, &target_ids, &source_ids, out);
    // The bus entity owning a bus-owned strip is scope-owned under
    // `Bus` — `ConfigureBus` is its only candidate edit.
    if fields.owns(StripField::Bus)
        && let StripOwner::Bus(bus_id) = strip_entity.owner
    {
        out.insert(object(pid, ObjectKind::Bus, bus_id.to_tagged()));
    }
    Ok(())
}

/// Routing-field ownership for one strip scope (synvelis#550): a
/// connection is scope-owned when its *source* endpoint is owned by
/// the scoped strip (sends and strip-level routes) or by a
/// scope-owned chain processor, and the field family for its kind
/// is declared. Source-side ownership is the send/tap rule — the
/// scoped strip authors the outgoing edge; incoming feeds and
/// foreign sources stay shared boundary context. `Send` edges
/// additionally require a strip source (sends are strip-level by
/// contract). Scope-owned sends contribute their `SendConfig`
/// object and send-owned channel targets (folded into
/// `target_ids`/`out`); the returned send ids feed the shared
/// lane/source/assignment loops in [`strip_fields_objects`].
fn strip_routing_objects(
    project: &Project,
    strip: StripId,
    fields: &StripDomainMask,
    scoped_procs: &BTreeSet<ProcessorId>,
    target_ids: &mut BTreeSet<ParameterTargetId>,
    out: &mut BTreeSet<SemanticObjectRef>,
) -> BTreeSet<SendId> {
    let pid = project.project_id;
    let mut owned_sends: BTreeSet<SendId> = BTreeSet::new();
    for conn in project.routing.connections.values() {
        let required = match conn.kind {
            ConnectionKind::Send(_) => StripField::Sends,
            ConnectionKind::Main => StripField::MainRoute,
            ConnectionKind::Sidechain => StripField::Sidechain,
        };
        if !fields.owns(required) {
            continue;
        }
        let Some(port) = project.routing.ports.get(&conn.source) else {
            continue;
        };
        let owned_source = match port.owner {
            PortOwner::Strip(owner) => owner == strip,
            PortOwner::Processor(owner) => {
                !matches!(conn.kind, ConnectionKind::Send(_)) && scoped_procs.contains(&owner)
            }
        };
        if !owned_source {
            continue;
        }
        out.insert(object(
            pid,
            ObjectKind::RoutingConnection,
            conn.id.to_tagged(),
        ));
        if let ConnectionKind::Send(send_id) = conn.kind {
            owned_sends.insert(send_id);
        }
    }
    // Send control closure: every control entity owned by a
    // scope-owned send joins the same closure sets — lanes and
    // assignments are collected by the shared loops in
    // `strip_fields_objects`, so a send gain target, its automation
    // and its modulation behave exactly like a declared channel
    // field.
    if fields.owns(StripField::Sends) {
        for send in project.routing.sends.values() {
            if owned_sends.contains(&send.id) {
                out.insert(object(pid, ObjectKind::SendConfig, send.id.to_tagged()));
            }
        }
        for target in project.control.targets.values() {
            if let ControlOwner::Send(send_id) = target.owner
                && owned_sends.contains(&send_id)
            {
                target_ids.insert(target.id);
                out.insert(object(
                    pid,
                    ObjectKind::ParameterTarget,
                    target.id.to_tagged(),
                ));
            }
        }
    }
    owned_sends
}

/// Modulation assignments touching the strip's channel-field targets
/// or strip-owned sources are provisionally collected, then filtered
/// to effect containment.
///
/// Effect containment: an assignment's audible effect lands on its
/// `target`, so it is scope-owned only when that target is — the
/// same rule automation lanes already follow. An optional
/// `depth_source` is a second parameter endpoint whose live value
/// scales the contribution, so it must be scope-owned too: a
/// candidate edit must never hang the declared field's modulation
/// depth on an undeclared target. Source-side affiliation alone
/// would let a candidate `SetModulationAssignment` (or an adopt
/// transplant of a live-side edit) reach parameters outside the
/// declared mask, e.g. a strip-owned LFO driving an undeclared
/// channel field. The post-filter also covers assignments collected
/// through processor closures under `Inserts`, whose far endpoint
/// may sit outside the scope.
fn strip_assignment_objects(
    project: &Project,
    target_ids: &BTreeSet<ParameterTargetId>,
    source_ids: &BTreeSet<ModulationSourceId>,
    out: &mut BTreeSet<SemanticObjectRef>,
) {
    let pid = project.project_id;
    for assignment in project.control.assignments.values() {
        if target_ids.contains(&assignment.target)
            || assignment
                .depth_source
                .is_some_and(|d| target_ids.contains(&d))
            || source_ids.contains(&assignment.source)
        {
            out.insert(object(
                pid,
                ObjectKind::ModulationAssignment,
                assignment.id.to_tagged(),
            ));
        }
    }
    let owned_targets: BTreeSet<String> = out
        .iter()
        .filter(|o| o.kind == ObjectKind::ParameterTarget)
        .map(|o| o.stable_id.clone())
        .collect();
    let contained: BTreeSet<String> = project
        .control
        .assignments
        .values()
        .filter(|a| {
            owned_targets.contains(&a.target.to_tagged())
                && a.depth_source
                    .is_none_or(|ds| owned_targets.contains(&ds.to_tagged()))
        })
        .map(|a| a.id.to_tagged())
        .collect();
    out.retain(|o| o.kind != ObjectKind::ModulationAssignment || contained.contains(&o.stable_id));
}

/// A musical-time selection across tracks: the overlapping clips (when
/// `clips` is selected), their clip-local notes (when `notes` is
/// selected — implying clip ownership), and each clip's control
/// closure.
fn arrangement_objects(
    project: &Project,
    tracks: &[TrackId],
    time: &MusicalRange,
    fields: ArrangementDomainMask,
    out: &mut BTreeSet<SemanticObjectRef>,
) -> Result<(), Error> {
    let pid = project.project_id;
    for clip_id in arrangement_clips(project, tracks, time)? {
        if fields.clips || fields.notes {
            out.insert(object(pid, ObjectKind::Clip, clip_id.to_tagged()));
        }
        if fields.notes {
            for note in project.notes.values().filter(|n| n.clip == clip_id) {
                out.insert(object(pid, ObjectKind::Note, note.id.to_tagged()));
            }
        }
        let mut owners = BTreeSet::new();
        owners.insert(ControlOwner::Clip(clip_id));
        control_closure(project, &owners, out);
    }
    Ok(())
}

/// Entities owned by one processor: itself, every port it owns, and
/// its processor-owned control closure.
fn processor_objects(
    project: &Project,
    processor: ProcessorId,
    out: &mut BTreeSet<SemanticObjectRef>,
) {
    let pid = project.project_id;
    out.insert(object(pid, ObjectKind::Processor, processor.to_tagged()));
    for port in project.routing.ports.values() {
        if port.owner == PortOwner::Processor(processor) {
            out.insert(object(pid, ObjectKind::SemanticPort, port.id.to_tagged()));
        }
    }
    let mut owners = BTreeSet::new();
    owners.insert(ControlOwner::Processor(processor));
    control_closure(project, &owners, out);
}

/// Processors of `range` in chain order (inclusive `start..=end`).
pub(crate) fn range_processors(
    project: &Project,
    range: &ProcessingRangeRef,
) -> Result<Vec<ProcessorId>, Error> {
    let chain = project
        .routing
        .chains
        .get(&range.chain)
        .ok_or_else(|| Error::NotFound(format!("chain {}", range.chain)))?;
    let start = chain
        .processors
        .iter()
        .position(|p| *p == range.start)
        .ok_or_else(|| Error::NotFound(format!("processor {}", range.start)))?;
    let end = chain
        .processors
        .iter()
        .position(|p| *p == range.end)
        .ok_or_else(|| Error::NotFound(format!("processor {}", range.end)))?;
    if start > end {
        return Err(Error::Validation(format!(
            "processing range end {} precedes start {}",
            range.end, range.start
        )));
    }
    Ok(chain.processors[start..=end].to_vec())
}

/// Clips on `tracks` whose musical placement overlaps `time`.
///
/// Only `Musical` anchor + `Musical` extent clips participate — an
/// absolute-anchored clip has no stable musical span to compare
/// against the scope's musical range and is excluded (documented CB-01
/// limitation; real adapters refine this per domain).
fn arrangement_clips(
    project: &Project,
    tracks: &[TrackId],
    time: &MusicalRange,
) -> Result<Vec<ClipId>, Error> {
    let mut out = Vec::new();
    for clip in project.clips.values() {
        let Some(lane) = project.lanes.get(&clip.lane_id) else {
            continue;
        };
        let Some(track) = project.tracks.get(&lane.track_id) else {
            continue;
        };
        if !tracks.contains(&track.id) {
            continue;
        }
        let Some(start) = musical_anchor(&clip.placement.anchor) else {
            continue;
        };
        let Some(end) = musical_extent_end(&clip.placement)? else {
            continue;
        };
        if start.value() < time.end().value() && time.start().value() < end.value() {
            out.push(clip.id);
        }
    }
    out.sort();
    Ok(out)
}

fn musical_anchor(anchor: &TimeAnchor) -> Option<MusicalTick> {
    match anchor {
        TimeAnchor::Musical(t) => Some(*t),
        TimeAnchor::Absolute(_) => None,
    }
}

fn musical_extent_end(placement: &ClipPlacement) -> Result<Option<MusicalTick>, Error> {
    let (Some(start), ClipExtent::Musical(extent)) =
        (musical_anchor(&placement.anchor), placement.extent)
    else {
        return Ok(None);
    };
    Ok(Some(start.checked_add(extent.value())?))
}

// ---------------------------------------------------------------------------
// fingerprint / value extraction
// ---------------------------------------------------------------------------

/// Canonical JSON view of one scope-owned object — the apply-surface
/// extractor plus the comping kinds the apply surface does not yet
/// transplant. `Ok(None)` = supported kind, absent entity.
pub(crate) fn scope_value(
    project: &Project,
    object: &SemanticObjectRef,
) -> Result<Option<Value>, Error> {
    match object.kind {
        ObjectKind::SmfClipVelocity => {
            let clip = ClipId::from_tagged(&object.stable_id)?;
            Ok(project
                .smf_clip_note_velocities
                .get(&clip)
                .map(serde_json::to_value)
                .transpose()?)
        }
        ObjectKind::TakeGroup => {
            let id = TakeGroupId::from_tagged(&object.stable_id)?;
            Ok(project
                .comp
                .take_groups
                .get(&id)
                .map(serde_json::to_value)
                .transpose()?)
        }
        ObjectKind::Comp => {
            let id = CompId::from_tagged(&object.stable_id)?;
            Ok(project
                .comp
                .comps
                .get(&id)
                .map(serde_json::to_value)
                .transpose()?)
        }
        ObjectKind::CompRegion => {
            let id = CompRegionId::from_tagged(&object.stable_id)?;
            Ok(project
                .comp
                .regions
                .get(&id)
                .map(serde_json::to_value)
                .transpose()?)
        }
        ObjectKind::CompTransition => {
            let id = CompTransitionId::from_tagged(&object.stable_id)?;
            Ok(project
                .comp
                .transitions
                .get(&id)
                .map(serde_json::to_value)
                .transpose()?)
        }
        _ => entity::entity_value(project, object).map_err(|e| Error::Validation(e.to_string())),
    }
}

/// Scope-content fingerprint — the canonical digest over the scope's
/// owned object set. Identical scoped content yields identical digests
/// across branches, candidates and the live project: this is the
/// render-reuse key and the adopt target hash.
///
/// # Errors
/// [`Error::Validation`] when an owned object cannot be extracted.
pub(crate) fn scope_fingerprint(
    project: &Project,
    scope: &VariantScope,
) -> Result<ContentDigest, Error> {
    let objects = scope_objects(project, scope)?;
    let mut parts = Vec::with_capacity(objects.len());
    for object in &objects {
        let value = scope_value(project, object)?;
        // A clip with no edit retains the legacy scope digest, including
        // v23 candidates now readable through the existing migration.
        if object.kind == ObjectKind::SmfClipVelocity && value.is_none() {
            continue;
        }
        let kind =
            serde_json::to_string(&object.kind).map_err(|e| Error::Validation(e.to_string()))?;
        let text = match &value {
            Some(v) => serde_json::to_string(v).map_err(|e| Error::Validation(e.to_string()))?,
            None => "null".to_owned(),
        };
        parts.push(format!("{kind}|{}|{text}", object.stable_id));
    }
    Ok(ContentDigest::sha256(parts.join("\n").as_bytes()))
}

/// Live scope digest for intents — see [`scope_fingerprint`].
///
/// # Errors
/// Propagates [`scope_fingerprint`] errors.
pub fn scope_digest(project: &Project, scope: &VariantScope) -> Result<ContentDigest, Error> {
    scope_fingerprint(project, scope)
}

/// `true` when two scopes own at least one common object inside
/// `project` — the persisted/at-fork overlap oracle. Disjoint scopes
/// coexist; any shared object makes the scopes conflicting.
///
/// # Errors
/// Propagates [`scope_objects`] errors (invalid scope references).
pub(crate) fn scopes_conflict(
    project: &Project,
    a: &VariantScope,
    b: &VariantScope,
) -> Result<bool, Error> {
    let oa = scope_objects(project, a)?;
    let ob = scope_objects(project, b)?;
    Ok(!oa.is_disjoint(&ob))
}

/// Structural validation of a scope against `project`: root references
/// resolve, ranges are ordered, selections are non-empty.
///
/// # Errors
/// [`Error::NotFound`]/[`Error::Validation`].
pub(crate) fn validate_scope_structure(
    project: &Project,
    scope: &VariantScope,
) -> Result<(), Error> {
    match scope {
        VariantScope::AudioClip { clip } | VariantScope::MidiClip { clip } => {
            if !project.clips.contains_key(clip) {
                return Err(Error::NotFound(format!("clip {clip}")));
            }
        }
        VariantScope::TakeUsage { target } => {
            if !project.comp.take_groups.contains_key(&target.take_group) {
                return Err(Error::NotFound(format!("take group {}", target.take_group)));
            }
        }
        VariantScope::InstrumentSlot { processor } => {
            if !project.routing.processors.contains_key(processor) {
                return Err(Error::NotFound(format!("processor {processor}")));
            }
        }
        VariantScope::ProcessingRange { range } => {
            range_processors(project, range)?;
        }
        VariantScope::StripFields { strip, fields } => {
            if !project.routing.strips.contains_key(strip) {
                return Err(Error::NotFound(format!("strip {strip}")));
            }
            if !fields.any() {
                return Err(Error::Validation("empty strip domain mask".into()));
            }
        }
        VariantScope::Arrangement {
            tracks,
            time,
            fields,
        } => {
            if tracks.is_empty() {
                return Err(Error::Validation("arrangement scope has no tracks".into()));
            }
            let mut dedup = BTreeSet::new();
            for track in tracks {
                if !dedup.insert(*track) {
                    return Err(Error::Validation(format!("duplicate track {track}")));
                }
                if !project.tracks.contains_key(track) {
                    return Err(Error::NotFound(format!("track {track}")));
                }
            }
            if time.is_empty() {
                return Err(Error::Validation(
                    "arrangement scope has empty time range".into(),
                ));
            }
            if !fields.any() {
                return Err(Error::Validation("empty arrangement domain mask".into()));
            }
        }
    }
    Ok(())
}
