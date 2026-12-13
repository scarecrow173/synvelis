use std::io::{self, Write};

use serde::Serialize;
use serde_json::ser::{CompactFormatter, Formatter};

use crate::project::Project;
use crate::smf::{SmfChunk, SmfEventKind};

use super::{MergeBudget, MergeConflict, MergeError, MergeInput, MergeIssue, MergedChange};

impl MergeBudget {
    pub(super) fn capped(self) -> Self {
        let ceiling = Self::default();
        Self {
            max_input_bytes: self.max_input_bytes.min(ceiling.max_input_bytes),
            max_entities: self.max_entities.min(ceiling.max_entities),
            max_rows: self.max_rows.min(ceiling.max_rows),
            max_plan_bytes: self.max_plan_bytes.min(ceiling.max_plan_bytes),
        }
    }
}

struct ByteLimit<W> {
    writer: W,
    remaining: usize,
}

impl<W: Write> Write for ByteLimit<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let written = self.writer.write(bytes)?;
        self.remaining -= written;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

// The projected Project includes an open JSON Render Policy. Bound nesting
// before recursive comparison and before a serializer can exhaust the stack.
#[derive(Default)]
struct DepthLimit(usize);

impl DepthLimit {
    fn descend(&mut self) -> io::Result<()> {
        if self.0 == 128 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.0 += 1;
        Ok(())
    }
}

impl Formatter for DepthLimit {
    fn begin_array<W: Write + ?Sized>(&mut self, writer: &mut W) -> io::Result<()> {
        self.descend()?;
        CompactFormatter.begin_array(writer)
    }

    fn end_array<W: Write + ?Sized>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0 -= 1;
        CompactFormatter.end_array(writer)
    }

    fn begin_object<W: Write + ?Sized>(&mut self, writer: &mut W) -> io::Result<()> {
        self.descend()?;
        CompactFormatter.begin_object(writer)
    }

    fn end_object<W: Write + ?Sized>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0 -= 1;
        CompactFormatter.end_object(writer)
    }
}

pub(super) fn preflight(input: &MergeInput<'_>, budget: MergeBudget) -> Result<(), MergeError> {
    let mut writer = ByteLimit {
        writer: io::sink(),
        remaining: budget.max_input_bytes,
    };
    for snap in [input.base, input.ours, input.theirs] {
        // VCS-02 builds a full raw-ID index before its scoped entity budget
        // is checked. Bound the projected input, including out-of-scope data.
        let project = snap.projection.project();
        check_smf_clone(project, writer.remaining)?;
        let data = (&snap.identity, project, &snap.assets, &snap.opaque_state);
        let mut serializer =
            serde_json::Serializer::with_formatter(&mut writer, DepthLimit::default());
        data.serialize(&mut serializer)
            .map_err(|error| match error.io_error_kind() {
                Some(io::ErrorKind::FileTooLarge) => MergeError::BudgetExceeded {
                    limit: "max_input_bytes",
                },
                Some(io::ErrorKind::InvalidData) => MergeError::BudgetExceeded {
                    limit: "max_input_depth",
                },
                _ => MergeError::Internal,
            })?;
    }
    Ok(())
}

pub(super) fn resolution_bytes(material: &impl Serialize) -> Option<Vec<u8>> {
    let mut writer = ByteLimit {
        writer: Vec::new(),
        remaining: MergeBudget::default().max_plan_bytes,
    };
    let mut serializer = serde_json::Serializer::with_formatter(&mut writer, DepthLimit::default());
    material.serialize(&mut serializer).ok()?;
    Some(writer.writer)
}

fn check_smf_clone(project: &Project, mut remaining: usize) -> Result<(), MergeError> {
    // SmfDocument's serde `into` clones tracks before reaching the writer.
    // Charge a lower bound on its encoded size before permitting that clone.
    let mut charge = |amount| -> Result<(), MergeError> {
        remaining = remaining
            .checked_sub(amount)
            .ok_or(MergeError::BudgetExceeded {
                limit: "max_input_bytes",
            })?;
        Ok(())
    };
    charge(project.smf_documents.len().saturating_mul(30))?;
    for document in project.smf_documents.values() {
        charge(document.tracks.len().saturating_mul(12))?;
        for track in &document.tracks {
            charge(track.events.len().saturating_mul(20))?;
            for event in &track.events {
                match &event.kind {
                    SmfEventKind::TrackName { bytes } => charge(bytes.len())?,
                    SmfEventKind::MetaOther { data, .. } | SmfEventKind::Sysex { data, .. } => {
                        charge(data.len())?;
                    }
                    _ => {}
                }
            }
        }
        // Issue #1007: provenance carries the whole source file plus
        // every opaque chunk payload — the dominant serialized cost
        // of an SMF-backed document.
        if let Some(provenance) = &document.provenance {
            charge(provenance.bytes.len())?;
            charge(provenance.chunks.len().saturating_mul(24))?;
            for chunk in &provenance.chunks {
                if let SmfChunk::Opaque { data, .. } = chunk {
                    charge(data.len())?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn plan_bytes(
    budget: MergeBudget,
    changes: &[MergedChange],
    conflicts: &[MergeConflict],
    unresolved: &[MergeIssue],
    material: &impl Serialize,
) -> Result<Vec<u8>, MergeError> {
    if changes.len() + conflicts.len() + unresolved.len() > budget.max_rows {
        return Err(MergeError::BudgetExceeded { limit: "max_rows" });
    }
    let mut writer = ByteLimit {
        writer: Vec::new(),
        remaining: budget.max_plan_bytes,
    };
    serde_json::to_writer(&mut writer, material).map_err(|error| {
        if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
            MergeError::BudgetExceeded {
                limit: "max_plan_bytes",
            }
        } else {
            MergeError::Internal
        }
    })?;
    Ok(writer.writer)
}
