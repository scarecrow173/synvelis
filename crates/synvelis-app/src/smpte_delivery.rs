//! Bounded, non-RT readback for absolute MIDI on the session's existing per-node
//! transport. The bundle bind carries no write port; a projected `ProjectId` or
//! cloned snapshot cannot supply authority belonging to a new project owner.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    num::NonZeroU32,
    sync::Arc,
};

use ruviform_media_core::MidiEvent;
use synvelis_library::{ImportStore, ProjectBlobStore};
use synvelis_player::{
    MidiStageReport, instrument_node_for_clip,
    midi::smpte::{NoteRefusal, SmptePlaybackError, compile_smpte_note_clip},
};
use synvelis_project::{ClipId, ProcessorId, Project, controller::ProjectBaselineIdentity};

use crate::app::smpte_import::read_original_from_blob_port;

pub(crate) struct SmpteBundleRead {
    pub owner: ProjectBaselineIdentity,
    pub store: ImportStore,
    pub blobs: Arc<dyn ProjectBlobStore>,
}

/// An absolute clip is outside the finite note-only App routing contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmpteUnsupported {
    /// More than one absolute clip would share the same instrument ledger.
    MultipleAbsoluteClips,
    /// Absolute and metrical streams share at least one MIDI channel on
    /// this instrument, including a channel used only by a controller.
    MixedMetricalAndAbsolute,
    /// An original record is not an inert meta event or a supported note.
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
    for (processor, clips) in assignments {
        let multiple = clips.len() > 1;
        for clip_id in clips {
            let result = if multiple {
                Err(SmpteClipDelivery::Unsupported(
                    SmpteUnsupported::MultipleAbsoluteClips,
                ))
            } else {
                compile(project, clip_id, bundle, hz)
                    .and_then(|events| compose_note_clip(per_node.entry(processor), events))
            };
            let (delivery, pending) = match result {
                Ok(()) => (SmpteClipDelivery::NotReconciled, true),
                Err(reason) => (reason, false),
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

// Only channel-separated authored streams may share the same note ledger.
// Include every compiled event, not only notes: a controller-chase or a
// clip-terminal CC123 also owns its channel, even without a note at that frame.
fn used_channels(events: &[(i64, MidiEvent)]) -> u16 {
    events
        .iter()
        .fold(0, |mask, (_, event)| mask | (1 << event.channel.get()))
}

// On a shared node, retain every existing PPQN position and its relative
// order. Append the native-ordered SMPTE events, so the existing dispatch
// assigner and plan sort use (frame, insertion sequence) and PPQN comes
// before SMPTE at equal authored frames. Transport discontinuity synthesis
// (release/chase/panic) is unchanged and is not an authored event tie.
fn compose_note_clip(
    entry: Entry<'_, ProcessorId, Vec<(i64, MidiEvent)>>,
    absolute: Vec<(i64, MidiEvent)>,
) -> Result<(), SmpteClipDelivery> {
    match entry {
        Entry::Vacant(slot) => {
            slot.insert(absolute);
        }
        Entry::Occupied(mut slot) => {
            let metrical = slot.get_mut();
            if used_channels(metrical) & used_channels(&absolute) != 0 {
                return Err(SmpteClipDelivery::Unsupported(
                    SmpteUnsupported::MixedMetricalAndAbsolute,
                ));
            }
            metrical.try_reserve_exact(absolute.len()).map_err(|_| {
                SmpteClipDelivery::Invalid("unable to allocate mixed MIDI stream".into())
            })?;
            metrical.extend(absolute);
        }
    }
    Ok(())
}

fn compile(
    project: &Project,
    clip_id: ClipId,
    binding: Option<&SmpteBundleRead>,
    hz: u32,
) -> Result<Vec<(i64, MidiEvent)>, SmpteClipDelivery> {
    let binding = binding.ok_or(SmpteClipDelivery::BundleUnavailable)?;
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
    compile_smpte_note_clip(project, clip_id, &raw, rate).map_err(|error| match error {
        SmptePlaybackError::Record {
            track,
            ordinal,
            reason: NoteRefusal::UnsupportedMessage,
        } => SmpteClipDelivery::Unsupported(SmpteUnsupported::NonNoteRecord { track, ordinal }),
        other => SmpteClipDelivery::Invalid(other.to_string()),
    })
}
