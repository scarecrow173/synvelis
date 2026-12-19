//! Typed host-only actions for native SMF velocity candidates.

use synvelis_gateway::variant::VariantScopeKind;
use synvelis_project::controller::{ProjectBaselineIdentity, ProjectController};
use synvelis_project::smf::SmfClipNoteVelocityTarget;
use synvelis_project::variant::{
    AddBranchReceipt, BranchEditOp, BranchEditOpIntent, EditReceipt, ForkReceipt, VariantScope,
    add_branch, edit_branch_op, fork_variant_set,
};
use synvelis_project::{ClipId, ProjectOp, ProjectRevision, SnapshotCancel, VariantSetId};

use super::{BranchPin, VariantDiffDispatchError, VariantDiffEngine, VariantDiffReject};

/// Local host action. It is not deserialized or registered as a gateway
/// capability. The supplied clip is never inferred from selection or source.
#[derive(Clone, Debug)]
pub enum NativeSmfCandidateCommand {
    /// Open a variant set with its live branch and first candidate.
    Fork {
        /// Clip backed by a native PPQN SMF original.
        clip: ClipId,
    },
    /// Capture another candidate from the exact pinned branch.
    Add {
        /// Existing variant set.
        set: VariantSetId,
        /// Same clip as that set's scope.
        clip: ClipId,
        /// Explicit parent branch and content revision.
        parent: BranchPin,
    },
    /// Author a velocity on a pinned, non-adopted candidate.
    EditVelocity {
        /// Existing variant set.
        set: VariantSetId,
        /// Same clip as that set's scope.
        clip: ClipId,
        /// Candidate and expected content revision.
        candidate: BranchPin,
        /// Original source/file/ordinal/note proof.
        target: SmfClipNoteVelocityTarget,
        /// Positive MIDI 1 Note On velocity.
        velocity: u8,
    },
}

/// Project-side candidate results, using the existing variant receipts.
#[derive(Clone, Debug)]
pub enum NativeSmfCandidateReceipt {
    /// New variant set and its first two branches.
    Forked(ForkReceipt),
    /// Additional branch created inside the existing set.
    Added(AddBranchReceipt),
    /// Candidate content changed without adopting it.
    Edited(EditReceipt),
}

impl VariantDiffEngine {
    /// Run an explicitly pinned native-SMF action through the same adapter
    /// and bundle content store the Difference Explorer uses for adoption.
    ///
    /// # Errors
    /// Loaded owner or revision changed, missing or stale branch, invalid
    /// clip scope or note proof, or variant/store failure.
    pub fn native_smf_candidate(
        &self,
        controller: &mut ProjectController,
        owner: &ProjectBaselineIdentity,
        revision: ProjectRevision,
        command: &NativeSmfCandidateCommand,
    ) -> Result<NativeSmfCandidateReceipt, VariantDiffDispatchError> {
        use NativeSmfCandidateCommand as Action;
        use NativeSmfCandidateReceipt as Receipt;

        if !owner.matches(controller) || revision != controller.live_revision() {
            return Err(reject(VariantDiffReject::StaleRevision));
        }
        let clip = match command {
            Action::Fork { clip }
            | Action::Add { clip, .. }
            | Action::EditVelocity { clip, .. } => *clip,
        };
        let scope = native_scope(controller, clip)?;
        let adapter = self
            .ports
            .adapters
            .get(&VariantScopeKind::MidiClip)
            .ok_or_else(|| reject(VariantDiffReject::UnsupportedDomain))?;
        let mut store = self
            .ports
            .store
            .lock()
            .map_err(|_| reject(VariantDiffReject::CapabilityUnavailable))?;
        match command {
            Action::Fork { .. } => fork_variant_set(
                controller,
                adapter.as_ref(),
                &mut **store,
                &self.ports.resolver,
                scope,
                &SnapshotCancel::new(),
            )
            .map(Receipt::Forked),
            Action::Add { set, parent, .. } => {
                check_pin(controller, *set, &scope, parent, false)?;
                add_branch(
                    controller,
                    adapter.as_ref(),
                    &mut **store,
                    &self.ports.resolver,
                    *set,
                    parent.branch,
                    &SnapshotCancel::new(),
                )
                .map(Receipt::Added)
            }
            Action::EditVelocity {
                set,
                candidate,
                target,
                velocity,
                ..
            } => {
                check_pin(controller, *set, &scope, candidate, true)?;
                edit_branch_op(
                    controller,
                    adapter.as_ref(),
                    &mut **store,
                    &BranchEditOpIntent {
                        variant_set: *set,
                        branch: candidate.branch,
                        expected_branch_revision: candidate.revision,
                        op: BranchEditOp::Project(ProjectOp::SetSmfClipNoteVelocity {
                            clip_id: clip,
                            target: *target,
                            velocity: *velocity,
                        }),
                    },
                )
                .map(Receipt::Edited)
            }
        }
        .map_err(VariantDiffDispatchError::Variant)
    }
}

fn reject(reason: VariantDiffReject) -> VariantDiffDispatchError {
    VariantDiffDispatchError::Reject(reason)
}

fn native_scope(
    controller: &ProjectController,
    clip: ClipId,
) -> Result<VariantScope, VariantDiffDispatchError> {
    let project = controller.live();
    let source = project
        .clips
        .get(&clip)
        .ok_or_else(|| reject(VariantDiffReject::StaleContext))?
        .source_id;
    if project
        .smf_documents
        .get(&source)
        .is_none_or(|doc| doc.provenance.is_none())
    {
        return Err(reject(VariantDiffReject::UnsupportedDomain));
    }
    Ok(VariantScope::MidiClip { clip })
}

fn check_pin(
    controller: &ProjectController,
    set: VariantSetId,
    scope: &VariantScope,
    pin: &BranchPin,
    require_candidate: bool,
) -> Result<(), VariantDiffDispatchError> {
    let set = controller
        .live()
        .variant_sets
        .get(&set)
        .ok_or_else(|| reject(VariantDiffReject::StaleContext))?;
    if &set.scope != scope {
        return Err(reject(VariantDiffReject::StaleContext));
    }
    if require_candidate && set.adopted == pin.branch {
        return Err(reject(VariantDiffReject::AlreadyAdopted));
    }
    let branch = set
        .branches
        .get(&pin.branch)
        .ok_or_else(|| reject(VariantDiffReject::UnknownBranch))?;
    if branch.content.revision() != pin.revision {
        return Err(reject(VariantDiffReject::StaleRevision));
    }
    Ok(())
}
