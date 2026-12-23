//! Bounded, non-RT readback for absolute MIDI on the session's existing per-node
//! transport. The bundle bind carries no write port; a projected `ProjectId` or
//! cloned snapshot cannot supply authority belonging to a new project owner.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    num::NonZeroU32,
    sync::Arc,
};

use ruviform_media_core::{MidiEvent, MidiKind, MidiValue, NOTE_LEDGER_CAPACITY, NoteLedger};
use synvelis_library::{ImportStore, ProjectBlobStore};
use synvelis_player::{
    MidiStageReport, instrument_node_for_clip,
    midi::smpte::{NoteRefusal, SmptePlaybackError, compile_smpte_transport_clip},
};
use synvelis_project::{ClipId, ProcessorId, Project, controller::ProjectBaselineIdentity};

use crate::app::smpte_import::read_original_from_blob_port;

pub(crate) struct SmpteBundleRead {
    pub owner: ProjectBaselineIdentity,
    pub store: ImportStore,
    pub blobs: Arc<dyn ProjectBlobStore>,
}

/// Current App verification envelope, not a hardware/ledger capacity claim.
/// Two is the smallest complete multi-source slice: source ordering, a
/// failed peer and shared-channel rejection all have two-source oracles.
/// General polyphony and processing-budget expansion are separate work.
pub(crate) const MAX_ABSOLUTE_CLIPS_PER_INSTRUMENT: usize = 2;

/// An absolute clip is outside the finite App routing contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmpteUnsupported {
    /// The number of absolute clips on one instrument exceeds the finite limit.
    MultipleAbsoluteClips,
    /// The instrument's two absolute clips share at least one MIDI channel.
    SharedAbsoluteChannels,
    /// Absolute and metrical streams share at least one MIDI channel on
    /// this instrument, including a channel used only by a controller.
    MixedMetricalAndAbsolute,
    /// The authored streams would evict a sounding note from this node.
    NoteLedgerCapacity {
        /// Absolute frame of the first note that would exceed the ledger.
        frame: i64,
        /// Maximum distinct sounding identities the attached node tracks.
        limit: usize,
    },
    /// Unsupported original record (legacy variant name). Only inert
    /// meta and supported MIDI 1.0 channel voice records are accepted;
    /// bank and channel-mode commands never imply standalone program support.
    NonNoteRecord {
        /// Source track, starting at zero.
        track: usize,
        /// Source record, starting at zero.
        ordinal: usize,
    },
}

/// App-owned status of an absolute clip, separated from metrical MIDI.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmpteClipDelivery {
    /// The audio prepare returned before the staging boundary.
    NotReconciled,
    /// No selected local bundle matches this actual loaded session owner.
    BundleUnavailable,
    /// No instrument head exists on the clip's owning lane's route.
    NoInstrument,
    /// This finite slice refuses to guess at composition or MIDI semantics.
    Unsupported(SmpteUnsupported),
    /// Original bytes could not be read from the selected bundle.
    ReadBackFailed,
    /// Transport compilation refused damaged or unrepresentable input.
    Invalid(String),
    /// A peer absolute clip on this instrument was refused. Neither
    /// absolute clip was admitted to the new instrument plan.
    PeerRefused {
        /// The first peer that failed in stable clip order.
        peer: ClipId,
    },
    /// The existing surface accepted a transport plan; not endpoint delivery.
    Staged(ProcessorId),
    /// The surface is missing, stale or refused staging.
    Failed {
        /// Intended instrument.
        processor: ProcessorId,
        /// Existing surface diagnostic.
        error: String,
    },
}

impl SmpteClipDelivery {
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::NotReconciled => "not-reconciled",
            Self::BundleUnavailable => "bundle-unavailable",
            Self::NoInstrument => "no-instrument",
            Self::Unsupported(_) => "unsupported",
            Self::ReadBackFailed => "readback-failed",
            Self::Invalid(_) => "invalid",
            Self::PeerRefused { .. } => "peer-refused",
            Self::Staged(_) => "staged-notes",
            Self::Failed { .. } => "stage-failed",
        }
    }
}

/// One absolute clip's routing and read-back verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmpteClipEvidence {
    /// Stable arrangement clip identity.
    pub clip_id: ClipId,
    /// Current disposition on the latest observed rebuild.
    pub delivery: SmpteClipDelivery,
    /// A rejected re-install or removal on this instrument. A refusal to
    /// compile new input is not proof that an older staged plan was cleared.
    pub reconcile_error: Option<String>,
}

pub(crate) fn not_reconciled(project: &Project) -> Vec<SmpteClipEvidence> {
    project
        .smpte_smf_clips
        .keys()
        .map(|&clip_id| SmpteClipEvidence {
            clip_id,
            delivery: SmpteClipDelivery::NotReconciled,
            reconcile_error: None,
        })
        .collect()
}

pub(crate) struct PreparedSmpteDelivery(Vec<(SmpteClipEvidence, Option<ProcessorId>, bool)>);

impl PreparedSmpteDelivery {
    pub fn finish(self, report: Option<&MidiStageReport>) -> Vec<SmpteClipEvidence> {
        self.0
            .into_iter()
            .map(|(mut evidence, processor, pending)| {
                if let Some(processor) = processor {
                    evidence.reconcile_error = report.and_then(|report| {
                        report
                            .errors
                            .iter()
                            .find(|(id, _)| *id == processor)
                            .map(|(_, error)| error.clone())
                    });
                }
                if let Some(processor) = processor.filter(|_| pending) {
                    evidence.delivery = match report {
                        Some(report) if report.staged.contains(&processor) => {
                            SmpteClipDelivery::Staged(processor)
                        }
                        Some(_) => SmpteClipDelivery::Failed {
                            processor,
                            error: evidence
                                .reconcile_error
                                .clone()
                                .unwrap_or_else(|| "processor has no control node".into()),
                        },
                        None => SmpteClipDelivery::Failed {
                            processor,
                            error: "no control surface attached".into(),
                        },
                    }
                }
                evidence
            })
            .collect()
    }
}

pub(crate) fn prepare(
    project: &Project,
    hz: u32,
    bundle: Option<&SmpteBundleRead>,
    owner: Option<&ProjectBaselineIdentity>,
    per_node: &mut BTreeMap<ProcessorId, Vec<(i64, MidiEvent)>>,
) -> PreparedSmpteDelivery {
    let mut evidence = Vec::with_capacity(project.smpte_smf_clips.len());
    let bundle = bundle.filter(|binding| owner == Some(&binding.owner));
    let mut assignments: BTreeMap<ProcessorId, Vec<ClipId>> = BTreeMap::new();
    for &clip_id in project.smpte_smf_clips.keys() {
        let Some(processor) = instrument_node_for_clip(project, clip_id) else {
            evidence.push((
                SmpteClipEvidence {
                    clip_id,
                    delivery: SmpteClipDelivery::NoInstrument,
                    reconcile_error: None,
                },
                None,
                false,
            ));
            continue;
        };
        assignments.entry(processor).or_default().push(clip_id);
    }
    for (processor, mut clips) in assignments {
        clips.sort_unstable();
        let result = compile_group(project, &clips, bundle, hz).and_then(|events| {
            compose_absolute_group(per_node.entry(processor), events).map_err(GroupRefusal::All)
        });
        let pending = result.is_ok();
        for clip_id in clips {
            let delivery = match &result {
                Ok(()) => SmpteClipDelivery::NotReconciled,
                Err(GroupRefusal::All(reason)) => reason.clone(),
                Err(GroupRefusal::Member { clip, reason }) if *clip == clip_id => reason.clone(),
                Err(GroupRefusal::Member { clip, .. }) => {
                    SmpteClipDelivery::PeerRefused { peer: *clip }
                }
            };
            evidence.push((
                SmpteClipEvidence {
                    clip_id,
                    delivery,
                    reconcile_error: None,
                },
                Some(processor),
                pending,
            ));
        }
    }
    evidence.sort_by_key(|(evidence, _, _)| evidence.clip_id);
    PreparedSmpteDelivery(evidence)
}

enum GroupRefusal {
    All(SmpteClipDelivery),
    Member {
        clip: ClipId,
        reason: SmpteClipDelivery,
    },
}

// Prepare the instrument's complete bounded cohort before exposing any of it
// to the PPQN plan map. A failure cannot leave a partially edited plan. The
// caller supplies ascending clip identity, and each stream remains in its
// native (tick, track, ordinal) order.
fn compile_group(
    project: &Project,
    clips: &[ClipId],
    bundle: Option<&SmpteBundleRead>,
    hz: u32,
) -> Result<Vec<(i64, MidiEvent)>, GroupRefusal> {
    if clips.len() > MAX_ABSOLUTE_CLIPS_PER_INSTRUMENT {
        return Err(GroupRefusal::All(SmpteClipDelivery::Unsupported(
            SmpteUnsupported::MultipleAbsoluteClips,
        )));
    }
    let bundle = bundle.ok_or(GroupRefusal::All(SmpteClipDelivery::BundleUnavailable))?;
    let mut combined = Vec::new();
    let mut channels = 0;
    for &clip in clips {
        let events = compile(project, clip, bundle, hz)
            .map_err(|reason| GroupRefusal::Member { clip, reason })?;
        let used = used_channels(&events);
        if channels & used != 0 {
            return Err(GroupRefusal::All(SmpteClipDelivery::Unsupported(
                SmpteUnsupported::SharedAbsoluteChannels,
            )));
        }
        channels |= used;
        if combined.is_empty() {
            combined = events;
        } else {
            combined.try_reserve_exact(events.len()).map_err(|_| {
                GroupRefusal::All(SmpteClipDelivery::Invalid(
                    "unable to allocate combined absolute MIDI stream".into(),
                ))
            })?;
            combined.extend(events);
        }
    }
    Ok(combined)
}

// Only channel-separated authored streams may share the same note ledger.
// Include every compiled event, not only notes: a controller-chase or a
// clip-terminal CC123 also owns its channel, even without a note at that frame.
fn used_channels(events: &[(i64, MidiEvent)]) -> u16 {
    events
        .iter()
        .fold(0, |mask, (_, event)| mask | (1 << event.channel.get()))
}

// On a shared node, retain every existing PPQN position and its relative
// order. Append the prepared SMPTE cohort so dispatch's (frame, insertion
// sequence) sorts equal authored frames as PPQN -> ascending absolute clip
// identity -> each clip's native order. Transport discontinuity synthesis
// (release/chase/panic) is unchanged and is not an authored event tie.
fn compose_absolute_group(
    entry: Entry<'_, ProcessorId, Vec<(i64, MidiEvent)>>,
    absolute: Vec<(i64, MidiEvent)>,
) -> Result<(), SmpteClipDelivery> {
    match entry {
        Entry::Vacant(slot) => {
            check_authored_note_capacity(&[], &absolute)?;
            slot.insert(absolute);
        }
        Entry::Occupied(mut slot) => {
            let metrical = slot.get_mut();
            if used_channels(metrical) & used_channels(&absolute) != 0 {
                return Err(SmpteClipDelivery::Unsupported(
                    SmpteUnsupported::MixedMetricalAndAbsolute,
                ));
            }
            check_authored_note_capacity(metrical, &absolute)?;
            metrical.try_reserve_exact(absolute.len()).map_err(|_| {
                SmpteClipDelivery::Invalid("unable to allocate mixed MIDI stream".into())
            })?;
            metrical.extend(absolute);
        }
    }
    Ok(())
}

// The source compiler admits unbanked programs, channel pressure, pitch and
// selected CCs independently. Repeated values of one kind/channel occupy
// just one slot; a second channel is separate. Key pressure is tracked by
// sounding voice rather than by this persistent channel inventory.
fn authored_channel_slot(kind: MidiKind, absolute: bool) -> Option<usize> {
    match kind {
        MidiKind::ControlChange { controller, .. } if absolute || controller.get() == 64 => {
            Some(usize::from(controller.get()))
        }
        MidiKind::PitchBend { .. } if absolute => Some(128),
        MidiKind::ChannelPressure { .. } if absolute => Some(129),
        MidiKind::ProgramChange { .. } if absolute => Some(130),
        _ => None,
    }
}

#[derive(Default)]
struct AuthoredChannelEvents {
    slots: [[u64; 3]; 16],
    count: usize,
}

impl AuthoredChannelEvents {
    fn observe(&mut self, channel: usize, slot: Option<usize>) {
        if let Some(slot) = slot {
            let word = &mut self.slots[channel][slot / 64];
            let bit = 1_u64 << (slot % 64);
            if *word & bit == 0 {
                *word |= bit;
                self.count += 1;
            }
        }
    }
}

// Presence, not the pressure value, is all the non-RT size check needs.
#[derive(Default)]
struct AuthoredKeyPressure([u128; 16]);

impl AuthoredKeyPressure {
    fn observe(&mut self, midi: &MidiEvent, ledger: &NoteLedger, held: u128, pedal: bool) {
        let seen = &mut self.0[usize::from(midi.channel.get())];
        match midi.kind {
            MidiKind::ControlChange { controller, value }
                if controller.get() == 64 && MidiValue::as_u7(value) < 64 =>
            {
                *seen &= !held;
            }
            MidiKind::PolyPressure { key, .. } => {
                let bit = 1_u128 << key.get();
                if held & bit != 0 || midi.note_identity().is_some_and(|id| ledger.is_active(id)) {
                    *seen |= bit;
                }
            }
            MidiKind::NoteOn { key, velocity } if velocity != 0 => *seen &= !(1_u128 << key.get()),
            MidiKind::NoteOff { key, .. } | MidiKind::NoteOn { key, .. } if !pedal => {
                *seen &= !(1_u128 << key.get());
            }
            _ => {}
        }
    }

    fn count(&self) -> usize {
        self.0.iter().map(|bits| bits.count_ones() as usize).sum()
    }
}

// Only the authored-plan contribution is checked here. The node still owns
// live input and transport chase limits. Use the same ledger as the real
// node to catch capacity-driven early releases before publishing any part
// of the absolute cohort, and leave any existing PPQN arm unchanged.
fn check_authored_note_capacity(
    metrical: &[(i64, MidiEvent)],
    absolute: &[(i64, MidiEvent)],
) -> Result<(), SmpteClipDelivery> {
    let events =
        metrical
            .iter()
            .chain(absolute)
            .enumerate()
            .filter_map(|(sequence, (frame, midi))| {
                let absolute = sequence >= metrical.len();
                let slot = authored_channel_slot(midi.kind, absolute);
                (midi.effective_note_state().is_some()
                    || slot.is_some()
                    || (absolute && matches!(midi.kind, MidiKind::PolyPressure { .. })))
                .then_some((sequence, *frame, midi, slot))
            });
    let count = events.clone().count();
    if count <= NOTE_LEDGER_CAPACITY {
        return Ok(());
    }
    let mut ordered = Vec::new();
    ordered.try_reserve_exact(count).map_err(|_| {
        SmpteClipDelivery::Invalid("unable to allocate authored note capacity check".into())
    })?;
    ordered.extend(events);
    // Same frame/insertion order as the wholesale node install, without
    // changing the published stream or inventing note-off precedence.
    ordered.sort_unstable_by_key(|&(sequence, frame, _, _)| (frame, sequence));
    let mut ledger = NoteLedger::new();
    // Key-up can leave an audible voice in a sustained absolute clip. Count
    // these beside pressed keys across the instrument; the MIDI input here
    // comes from the product's group-zero SMF lowering.
    let mut down = [false; 16];
    let mut channel_events = AuthoredChannelEvents::default();
    let mut key_pressure = AuthoredKeyPressure::default();
    let mut retained = [0_u128; 16];
    let mut pedal_count = 0_usize;
    let mut first_scratch_overflow = None;
    let mut ordered = ordered.into_iter().peekable();
    while let Some((sequence, frame, midi, slot)) = ordered.next() {
        let ch = usize::from(midi.channel.get());
        if sequence >= metrical.len() {
            key_pressure.observe(midi, &ledger, retained[ch], down[ch]);
        }
        channel_events.observe(ch, slot);
        match midi.kind {
            MidiKind::ControlChange { controller, value } if controller.get() == 64 => {
                down[ch] = MidiValue::as_u7(value) >= 64;
                if !down[ch] {
                    pedal_count -= retained[ch].count_ones() as usize;
                    retained[ch] = 0;
                }
            }
            MidiKind::NoteOn { key, velocity } if velocity != 0 => {
                // The bounded absolute compiler already refuses an ambiguous
                // re-attack; metrical sources keep their existing ledger rule.
                let bit = 1_u128 << key.get();
                if retained[ch] & bit != 0 {
                    retained[ch] &= !bit;
                    pedal_count -= 1;
                }
            }
            _ => {}
        }
        let changed = ledger.feed(midi);
        if changed
            && down[ch]
            && midi.is_note_off()
            && let Some(id) = midi.note_identity()
        {
            let bit = 1_u128 << id.key.get();
            if retained[ch] & bit == 0 {
                retained[ch] |= bit;
                pedal_count += 1;
            }
        }
        if ledger.take_overflow()
            || (pedal_count != 0 && ledger.active_count() + pedal_count > NOTE_LEDGER_CAPACITY)
        {
            return Err(SmpteClipDelivery::Unsupported(
                SmpteUnsupported::NoteLedgerCapacity {
                    frame,
                    limit: NOTE_LEDGER_CAPACITY,
                },
            ));
        }
        // Channel state, voice-local expression and each pedal-only
        // key-on/off pair must fit together, even before live input.
        // Check a reachable inter-event position, never a transient ordering
        // within a single frame. The node still owns live/history limits.
        if pedal_count != 0
            && first_scratch_overflow.is_none()
            && ordered
                .peek()
                .is_some_and(|&(_, next, _, _)| next.saturating_sub(frame) > 1)
        {
            let needed = channel_events.count
                + 2 * pedal_count
                + ledger.active_count()
                + key_pressure.count();
            if needed > ruviform_plugin_core::ChaseStats::EVENT_CAPACITY {
                first_scratch_overflow = Some((frame, needed));
            }
        }
    }
    // Preserve the more fundamental note-ledger refusal if the same
    // authored stream also exceeded its voice limit.
    if let Some((frame, needed)) = first_scratch_overflow {
        return Err(SmpteClipDelivery::Invalid(format!(
            "pedal chase after frame {frame} needs at least {needed} events; SDK capacity is {}",
            ruviform_plugin_core::ChaseStats::EVENT_CAPACITY
        )));
    }
    Ok(())
}

fn compile(
    project: &Project,
    clip_id: ClipId,
    binding: &SmpteBundleRead,
    hz: u32,
) -> Result<Vec<(i64, MidiEvent)>, SmpteClipDelivery> {
    let source = project
        .smpte_smf_clips
        .get(&clip_id)
        .and_then(|clip| project.smpte_smf_imports.get(&clip.import_id))
        .copied()
        .ok_or_else(|| SmpteClipDelivery::Invalid("no registered SMPTE original".into()))?;
    let asset = project
        .assets
        .get(&source.asset_id())
        .ok_or_else(|| SmpteClipDelivery::Invalid("no registered SMPTE asset".into()))?;
    source
        .verify_asset(asset)
        .map_err(|e| SmpteClipDelivery::Invalid(e.to_string()))?;
    let raw = read_original_from_blob_port(&binding.store, binding.blobs.as_ref(), source)
        .map_err(|_| SmpteClipDelivery::ReadBackFailed)?;
    let rate = NonZeroU32::new(hz)
        .ok_or_else(|| SmpteClipDelivery::Invalid("missing sample rate".into()))?;
    compile_smpte_transport_clip(project, clip_id, &raw, rate).map_err(|error| match error {
        SmptePlaybackError::Record {
            track,
            ordinal,
            reason: NoteRefusal::UnsupportedMessage,
        } => SmpteClipDelivery::Unsupported(SmpteUnsupported::NonNoteRecord { track, ordinal }),
        SmptePlaybackError::Original(error) => SmpteClipDelivery::Invalid(error.to_string()),
        other => SmpteClipDelivery::Invalid(other.to_string()),
    })
}
