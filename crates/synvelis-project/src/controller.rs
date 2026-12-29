//! `ProjectController`: the single writer for project authoring state.
//!
//! Commands carry an `expected_revision`; validation is total before any
//! mutation (applied onto a clone, swapped in on success) so a rejected
//! command leaves the live project untouched. Undo/redo restore content
//! only — the live revision always advances, never rewinds, and saved
//! state is unaffected.

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::{
    error::Error,
    id::IdGenerator,
    project::Project,
    store::{
        HeadCasError, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope,
        recording_reservations::RecordingRetirementLedger,
    },
};

/// Undo/history provenance types and authoritative manifest correlation.
pub mod history_provenance;

use history_provenance::{
    HistoryContentProvenance, PluginStateProvenanceAnnotation, ProvenanceAnnotationOutcome,
    SavedContentState, correlate_manifest,
};

/// Monotonic live revision (never rewound by undo/redo).
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ProjectRevision(pub u64);

#[path = "save_job.rs"]
mod save_job;

pub use save_job::{FrozenSaveInput, FrozenSaveSnapshot};

mod preset_history;
pub use preset_history::{PreparedPresetHistoryStep, PresetHistoryDirection};

/// Record of the last successful save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedState {
    /// The live revision at save time.
    pub revision: ProjectRevision,
    /// Snapshot name the store's HEAD points at.
    pub head: String,
}

/// A domain mutation request bound to a revision expectation.
#[derive(Clone, Debug)]
pub struct Command<O> {
    /// Must equal the controller's live revision or the command is stale.
    pub expected_revision: ProjectRevision,
    /// The operation to validate then apply.
    pub op: O,
}

/// A domain operation against the project aggregate.
///
/// `validate` must be side-effect free and total: after it passes,
/// `apply` performs the mutation. Fresh IDs are drawn from the injected
/// generator inside `apply` so validation stays pure.
pub trait Operation {
    /// Checks all targets, references and state legality.
    ///
    /// # Errors
    /// Any [`Error`] variant when the operation is not legal now.
    fn validate(&self, project: &Project) -> Result<(), Error>;

    /// Mutates the project. Called only after `validate` passed, on a
    /// scratch clone — a returned error discards every partial change.
    ///
    /// # Errors
    /// Any [`Error`] variant; callers treat it as "project unchanged".
    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error>;
}

/// Process-local identity of one loaded controller baseline.
///
/// Equal project IDs, revisions or contents do not establish this identity.
/// A successful load replaces the baseline; edits, undo/redo and save do
/// not. This is not a persisted identifier or a substitute for a revision.
#[derive(Clone, Debug)]
pub struct ProjectBaselineIdentity(Arc<()>);

impl PartialEq for ProjectBaselineIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ProjectBaselineIdentity {}

impl ProjectBaselineIdentity {
    /// Whether this is still the baseline of the given controller.
    #[must_use]
    pub fn matches(&self, controller: &ProjectController) -> bool {
        self == &controller.baseline_identity
    }
}

/// Read-only witness that a particular controller still has the same live
/// content epoch. Cloning and dropping belong off RT; checking is an atomic
/// read only. A lease gives no right to access or alter a project.
#[derive(Clone)]
pub struct ProjectRevisionLease(Arc<AtomicBool>);

impl ProjectRevisionLease {
    /// Whether the controller has not yet retired this epoch. This does not
    /// synchronize with a reader already in flight.
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

struct RevisionLeaseOwner(Arc<AtomicBool>);

impl Drop for RevisionLeaseOwner {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The authoritative in-memory project editor. Commands of any
/// [`Operation`] type may be applied; the operation type is a parameter
/// of [`ProjectController::apply`], not of the controller.
pub struct ProjectController {
    baseline_identity: ProjectBaselineIdentity,
    revision_lease: OnceLock<RevisionLeaseOwner>,
    live: Project,
    live_provenance: HistoryContentProvenance,
    live_revision: u64,
    generator: Box<dyn IdGenerator>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    saved: Option<SavedState>,
    recording_retirements: RecordingRetirementLedger,
    pending_recording_retirements: Option<RecordingRetirementLedger>,
}

struct HistoryEntry {
    project: Project,
    provenance: HistoryContentProvenance,
    // Marker on the history edge: this transition requires an engine
    // precommit, not an ordinary Project-first undo/redo.
    preset_processor: Option<crate::ProcessorId>,
}

impl ProjectController {
    /// Creates a controller over `project` at revision 0.
    #[must_use]
    pub fn new(project: Project, generator: Box<dyn IdGenerator>) -> Self {
        let live_provenance = HistoryContentProvenance::unsaved(&project, ProjectRevision(0));
        Self {
            baseline_identity: ProjectBaselineIdentity(Arc::new(())),
            revision_lease: OnceLock::new(),
            recording_retirements: RecordingRetirementLedger::empty(project.project_id),
            pending_recording_retirements: None,
            live: project,
            live_provenance,
            live_revision: 0,
            generator,
            undo: Vec::new(),
            redo: Vec::new(),
            saved: None,
        }
    }

    /// Creates a controller over `project` already positioned at
    /// `revision` — the mirror counterpart of [`Self::new`] for
    /// dry-run controllers that must answer [`Self::live_revision`]
    /// with the CAS position of the live controller they shadow
    /// (e.g. a job-thread import dry run seeded from the session's
    /// live project). Undo/redo history and `saved` start empty,
    /// exactly as `new` — the asserted revision is trusted, never
    /// derived.
    #[must_use]
    pub fn new_at_revision(
        project: Project,
        revision: ProjectRevision,
        generator: Box<dyn IdGenerator>,
    ) -> Self {
        let live_provenance = HistoryContentProvenance::unknown_baseline(&project, revision);
        Self {
            baseline_identity: ProjectBaselineIdentity(Arc::new(())),
            revision_lease: OnceLock::new(),
            recording_retirements: RecordingRetirementLedger::empty(project.project_id),
            pending_recording_retirements: None,
            live: project,
            live_provenance,
            live_revision: revision.0,
            generator,
            undo: Vec::new(),
            redo: Vec::new(),
            saved: None,
        }
    }

    /// Capture this controller's current in-memory baseline identity.
    ///
    /// Pair it with a revision to qualify delayed read-side results.
    #[must_use]
    pub fn baseline_identity(&self) -> ProjectBaselineIdentity {
        self.baseline_identity.clone()
    }

    /// Issue a lease for the current live epoch. Successful edits, undo/redo,
    /// loads (including same revision/content), and controller destruction
    /// permanently retire it. Save metadata and rejected operations do not.
    #[must_use]
    pub fn revision_lease(&self) -> ProjectRevisionLease {
        let owner = self
            .revision_lease
            .get_or_init(|| RevisionLeaseOwner(Arc::new(AtomicBool::new(true))));
        ProjectRevisionLease(Arc::clone(&owner.0))
    }

    /// Verify that this lease originated from this controller's current epoch.
    #[must_use]
    pub fn owns_revision_lease(&self, lease: &ProjectRevisionLease) -> bool {
        self.revision_lease
            .get()
            .is_some_and(|owner| Arc::ptr_eq(&owner.0, &lease.0) && lease.is_live())
    }

    /// Retire witnesses before handing out unrestricted mutable controller
    /// access that could move this controller without dropping it.
    pub fn retire_revision_lease(&mut self) {
        drop(self.revision_lease.take());
    }

    /// The live project (read-only).
    #[must_use]
    pub fn live(&self) -> &Project {
        &self.live
    }

    /// The current live revision.
    #[must_use]
    pub fn live_revision(&self) -> ProjectRevision {
        ProjectRevision(self.live_revision)
    }

    /// The last saved state, if any.
    #[must_use]
    pub fn saved(&self) -> Option<&SavedState> {
        self.saved.as_ref()
    }

    /// Provenance metadata for the current live content.
    ///
    /// This is in-memory audit evidence only. It does not claim runtime
    /// plugin-state restoration or exactness.
    #[must_use]
    pub const fn live_content_provenance(&self) -> &HistoryContentProvenance {
        &self.live_provenance
    }

    /// Read-only provenance for undo/redo history states in the same order
    /// as [`Self::history_states`].
    pub fn history_content_provenance(&self) -> impl Iterator<Item = &HistoryContentProvenance> {
        self.undo
            .iter()
            .map(|entry| &entry.provenance)
            .chain(self.redo.iter().map(|entry| &entry.provenance))
    }

    /// Read-only view of the undo/redo stacks' project snapshots —
    /// states a caller can still return to via [`Self::undo`] /
    /// [`Self::redo`]. Recovery reference checks use this so media
    /// referenced only by an unsaved history state is not discarded.
    /// Iteration order is undo stack (oldest first) then redo stack.
    pub fn history_states(&self) -> impl Iterator<Item = &Project> {
        self.undo
            .iter()
            .map(|entry| &entry.project)
            .chain(self.redo.iter().map(|entry| &entry.project))
    }

    /// Opaque preset state CAS roots in the current live and all reachable
    /// in-memory undo/redo Project images. Saved snapshot/branch roots still
    /// have to be included by a future store GC; this method deletes nothing.
    #[must_use]
    pub fn retained_preset_state_digests(
        &self,
    ) -> std::collections::BTreeSet<crate::ContentDigest> {
        std::iter::once(self.live())
            .chain(self.history_states())
            .flat_map(|project| project.plugin_instances.preset_state_digests())
            .collect()
    }

    /// The ID-generator watermark a save *would* stamp right now.
    ///
    /// Read-only counterpart of the `id_watermark` assignment inside
    /// [`Self::save`]: the immutable snapshot resolver uses it to stamp
    /// captured clones without mutating live state, revisions, or the
    /// undo/redo stacks.
    #[must_use]
    pub fn snapshot_id_watermark(&self) -> u128 {
        self.generator.peek()
    }

    /// Draws the next raw ID value for an external reservation (a commit
    /// manifest recorded before its [`Operation`] is applied). The
    /// watermark persisted by the next successful apply or save accounts
    /// for the draw, so the value is not re-issued while this controller
    /// — or any save it produced — remains authoritative. An operation
    /// that consumes externally reserved IDs must `reseed` past them on
    /// apply so a reload from an older save cannot re-issue them.
    pub fn draw_raw_id(&mut self) -> u128 {
        self.enforce_retirement_floor();
        self.generator.next()
    }

    /// Returns the raw ID value the next [`Self::draw_raw_id`] would
    /// yield — the generator's current position without consuming it.
    /// Candidate edits stamp this as their `id_watermark` so the
    /// persisted watermark always sits above every reserved ID.
    #[must_use]
    pub fn peek_raw_id(&self) -> u128 {
        self.generator.peek()
    }

    /// Whether the exact reservation has been durably retired or is fenced
    /// pending reconciliation on the currently selected Project owner.
    #[must_use]
    pub fn recording_reservation_retired(
        &self,
        session: crate::RecordingSessionId,
        content_hash: &str,
    ) -> bool {
        self.recording_retirements.contains(session, content_hash)
            || self
                .pending_recording_retirements
                .as_ref()
                .is_some_and(|ledger| ledger.contains(session, content_hash))
    }

    /// An explicitly retired or indeterminate session cannot implicitly
    /// reserve replacement IDs for the same abandoned capture.
    #[must_use]
    pub fn recording_session_has_retirement(&self, session: crate::RecordingSessionId) -> bool {
        self.recording_retirements.contains_session(session)
            || self
                .pending_recording_retirements
                .as_ref()
                .is_some_and(|ledger| ledger.contains_session(session))
    }

    /// Whether this owner has any committed or indeterminate recording
    /// retirement metadata. This read-only admission witness does not
    /// claim unresolved metadata is durable, nor transfer its authority.
    #[must_use]
    pub fn has_recording_retirement_authority(&self) -> bool {
        !self.recording_retirements.entries().is_empty()
            || self.pending_recording_retirements.is_some()
    }

    /// The selected owner's confirmed reservations for same-identity copies.
    /// The caller must still compare this with the selected bundle's ledger.
    ///
    /// # Errors
    /// A writer has an indeterminate publication awaiting reconciliation.
    pub fn resolved_recording_retirements(&self) -> Result<&RecordingRetirementLedger, Error> {
        self.require_resolved_retirements()?;
        Ok(&self.recording_retirements)
    }

    pub(crate) fn recording_retirements(&self) -> &RecordingRetirementLedger {
        &self.recording_retirements
    }

    pub(crate) fn pending_recording_retirements(&self) -> Option<&RecordingRetirementLedger> {
        self.pending_recording_retirements.as_ref()
    }

    pub(crate) fn install_recording_retirements(&mut self, ledger: RecordingRetirementLedger) {
        if self.recording_retirements != ledger || self.pending_recording_retirements.is_some() {
            self.retire_revision_lease();
        }
        self.recording_retirements = ledger;
        self.pending_recording_retirements = None;
        self.enforce_retirement_floor();
    }

    pub(crate) fn fence_pending_recording_retirements(
        &mut self,
        ledger: RecordingRetirementLedger,
    ) {
        self.retire_revision_lease();
        self.pending_recording_retirements = Some(ledger);
        self.enforce_retirement_floor();
    }

    fn retirement_floor(&self) -> u128 {
        self.recording_retirements.allocator_floor().max(
            self.pending_recording_retirements
                .as_ref()
                .map_or(0, RecordingRetirementLedger::allocator_floor),
        )
    }

    fn enforce_retirement_floor(&mut self) {
        let floor = self.retirement_floor();
        if self.generator.peek() < floor {
            self.generator.reseed(floor);
        }
    }

    fn validate_recording_retirements(&self, project: &Project) -> Result<(), Error> {
        self.recording_retirements.validate_project(project)?;
        if let Some(pending) = &self.pending_recording_retirements {
            pending.validate_project(project)?;
        }
        Ok(())
    }

    fn require_resolved_retirements(&self) -> Result<(), Error> {
        if self.pending_recording_retirements.is_some() {
            return Err(Error::Store(
                "recording retirement publication requires reconciliation".into(),
            ));
        }
        Ok(())
    }

    /// Applies a command atomically.
    ///
    /// Validation failure or a stale expected revision leaves both the
    /// project and the revision untouched.
    ///
    /// # Errors
    /// [`Error::StaleRevision`] or any validation/apply error.
    #[allow(clippy::needless_pass_by_value)] // commands are consumed by design
    pub fn apply<O: Operation>(&mut self, command: Command<O>) -> Result<ProjectRevision, Error> {
        if command.expected_revision.0 != self.live_revision {
            return Err(Error::StaleRevision {
                expected: command.expected_revision.0,
                actual: self.live_revision,
            });
        }
        command.op.validate(&self.live)?;
        let mut next = self.live.clone();
        let applied = command.op.apply(&mut next, self.generator.as_mut());
        self.enforce_retirement_floor();
        applied?;
        self.validate_recording_retirements(&next)?;
        // The writer — not each op — owns the persisted-state
        // invariant: the post-apply state must satisfy the same oracle
        // `load` enforces, so no op can commit a snapshot the loader
        // would reject (e.g. a tempo edit that invalidates a comp's
        // source handles). A failure discards `next` untouched.
        next.validate_references()?;
        next.id_watermark = self.generator.peek();
        let next_revision = self.live_revision + 1;
        let next_provenance =
            HistoryContentProvenance::unsaved(&next, ProjectRevision(next_revision));
        self.retire_revision_lease();
        let previous = std::mem::replace(&mut self.live, next);
        let previous_provenance = std::mem::replace(&mut self.live_provenance, next_provenance);
        self.undo.push(HistoryEntry {
            project: previous,
            provenance: previous_provenance,
            preset_processor: None,
        });
        self.redo.clear();
        self.live_revision = next_revision;
        Ok(ProjectRevision(self.live_revision))
    }

    /// Preview-only staging of a routing intent (issue #105): runs the
    /// same [`crate::routing_tx::preflight`] the commit path runs, but
    /// on a dry-run ID generator seeded at the live watermark — nothing
    /// mutates, no IDs are consumed, no revision moves. UI drag/cancel
    /// gestures call this; only `apply` commits.
    ///
    /// # Errors
    /// The intent's typed [`crate::routing_tx::RoutingEditError`]
    /// collapsed into [`Error`].
    pub fn preview_routing(
        &self,
        intent: &crate::routing_tx::RoutingEditIntent,
    ) -> Result<crate::routing_tx::RoutingPlan, Error> {
        let mut dry = crate::id::CounterIdGenerator::new(self.live.id_watermark);
        crate::routing_tx::preflight(&self.live, intent, &mut dry)
            .map_err(crate::routing_tx::RoutingEditError::into_error)
    }

    /// Stored Undo image for admission checks without moving history.
    /// For a preset edge, [`Self::prepare_preset_history_step`] supplies
    /// the candidate with any subsequently verified sibling attachment.
    #[must_use]
    pub fn undo_candidate(&self) -> Option<&Project> {
        self.undo.last().map(|entry| &entry.project)
    }

    /// Read-only prospective content of the next redo.
    #[must_use]
    pub fn redo_candidate(&self) -> Option<&Project> {
        self.redo.last().map(|entry| &entry.project)
    }

    /// Reverts the most recent command's content. Issues a *new* live
    /// revision and reseeds the ID generator from the restored snapshot's
    /// `id_watermark` (documented re-issue behavior; no two entities with
    /// the same ID coexist on one revision).
    ///
    /// # Errors
    /// `Ok(false)` reports an empty history. Preset history edges require
    /// transactional engine adoption and cannot be moved by this call.
    pub fn undo(&mut self) -> Result<bool, Error> {
        if self
            .undo
            .last()
            .is_some_and(|entry| entry.preset_processor.is_some())
        {
            return Err(Error::Validation(
                "preset history requires transactional engine adoption".into(),
            ));
        }
        if let Some(entry) = self.undo.last() {
            self.validate_recording_retirements(&entry.project)?;
        }
        let Some(restored) = self.undo.pop() else {
            return Ok(false);
        };
        self.retire_revision_lease();
        let current = std::mem::replace(&mut self.live, restored.project);
        let current_provenance = std::mem::replace(&mut self.live_provenance, restored.provenance);
        self.redo.push(HistoryEntry {
            project: current,
            provenance: current_provenance,
            preset_processor: None,
        });
        self.live_revision += 1;
        self.generator
            .reseed(self.live.id_watermark.max(self.retirement_floor()));
        Ok(true)
    }

    /// Re-applies the most recently undone content (new live revision).
    ///
    /// # Errors
    /// `Ok(false)` reports an empty redo stack. Preset history edges require
    /// transactional engine adoption and cannot be moved by this call.
    pub fn redo(&mut self) -> Result<bool, Error> {
        if self
            .redo
            .last()
            .is_some_and(|entry| entry.preset_processor.is_some())
        {
            return Err(Error::Validation(
                "preset history requires transactional engine adoption".into(),
            ));
        }
        if let Some(entry) = self.redo.last() {
            self.validate_recording_retirements(&entry.project)?;
        }
        let Some(restored) = self.redo.pop() else {
            return Ok(false);
        };
        self.retire_revision_lease();
        let current = std::mem::replace(&mut self.live, restored.project);
        let current_provenance = std::mem::replace(&mut self.live_provenance, restored.provenance);
        self.undo.push(HistoryEntry {
            project: current,
            provenance: current_provenance,
            preset_processor: None,
        });
        self.live_revision += 1;
        self.generator
            .reseed(self.live.id_watermark.max(self.retirement_floor()));
        Ok(true)
    }

    /// Saves the live project through the store (temp → publish → HEAD).
    ///
    /// The save is an expected-head CAS against the HEAD this
    /// controller last adopted (`saved.head`, `None` before the first
    /// load/save): if another writer moved the store's HEAD since,
    /// the store reports the conflict and this method returns
    /// [`Error::Store`] carrying the typed `head CAS conflict`
    /// detail — `saved` is not advanced and the caller should
    /// [`Self::load`] before retrying (syn-io-02-head-cas). Stores
    /// without CAS support (`HeadCasError::Unsupported`) keep the
    /// unconditional publish — the single-writer contract they were
    /// written for is unchanged.
    ///
    /// # Errors
    /// Any store/serialization error, including a head CAS conflict;
    /// live and prior saved state persist.
    pub fn save(&mut self, store: &mut dyn ProjectStore) -> Result<SavedState, Error> {
        self.require_resolved_retirements()?;
        if RecordingRetirementLedger::read(store, self.live.project_id)?
            != self.recording_retirements
        {
            return Err(Error::Store(
                "recording retirement ledger changed since load".into(),
            ));
        }
        if let Some(picture) = &self.live.picture {
            picture.validate(&self.live)?;
        }
        if !self.live.cues.is_empty() {
            self.live
                .validate_cues(&crate::tempo::TickTimeMapping::new(&self.live.tempo_map)?)?;
        }
        self.live.id_watermark = self.generator.peek();
        let envelope = SnapshotEnvelope {
            schema_version: SCHEMA_VERSION,
            project_id: self.live.project_id,
            revision: ProjectRevision(self.live_revision),
            project: self.live.clone(),
        };
        let bytes = serde_json::to_vec(&envelope)?;
        let expected_head = self.saved.as_ref().map(|s| s.head.clone());
        let head = match store.save_cas(
            &envelope.project_id.to_tagged(),
            expected_head.as_deref(),
            ProjectRevision(self.live_revision),
            &bytes,
        ) {
            Ok(name) => name,
            Err(HeadCasError::Unsupported) => store.save(
                &envelope.project_id.to_tagged(),
                ProjectRevision(self.live_revision),
                &bytes,
            )?,
            Err(err) => return Err(err.into()),
        };
        let state = SavedState {
            revision: ProjectRevision(self.live_revision),
            head,
        };
        self.saved = Some(state.clone());
        self.live_provenance.mark_saved(SavedContentState {
            revision: state.revision,
            head: state.head.clone(),
        });
        Ok(state)
    }

    /// Applies plugin-state save/scan evidence to the live content
    /// provenance when it targets the exact saved revision/head.
    ///
    /// A stale target is reported rather than silently accepted. This
    /// method only annotates manifest correlation; it never represents
    /// runtime restoration.
    #[must_use]
    pub fn annotate_plugin_state_provenance(
        &mut self,
        annotation: &PluginStateProvenanceAnnotation,
    ) -> ProvenanceAnnotationOutcome {
        let target = SavedContentState {
            revision: annotation.project_revision,
            head: annotation.project_head.clone(),
        };
        if self.live_provenance.saved_state() != Some(&target) {
            return ProvenanceAnnotationOutcome::StaleTarget;
        }
        let correlation = correlate_manifest(
            self.live.project_id,
            &target,
            &annotation.outcome,
            &annotation.scan,
        );
        self.live_provenance.set_manifest_correlation(correlation);
        ProvenanceAnnotationOutcome::Applied
    }

    /// Loads the snapshot at the store's HEAD. On success the controller
    /// takes the saved state as its new baseline: `live_revision` becomes
    /// the saved revision and the undo/redo stacks are cleared. Successful
    /// load replaces the process-local baseline identity even when the
    /// stored revision and content repeat.
    ///
    /// Older supported schema versions are migrated through
    /// `crate::migration`'s ordered registry — the source snapshot bytes
    /// stay immutable. A migrated load counts as one implicit revision
    /// step (`live_revision = saved + 1`) so the next save publishes a
    /// new snapshot name and can never overwrite the old body; `saved`
    /// still records the HEAD the load came from.
    ///
    /// # Errors
    /// Missing HEAD, parse failure, [`Error::UnsupportedSchema`], or a
    /// failed reference check — in all cases prior state is preserved.
    pub fn load(&mut self, store: &dyn ProjectStore) -> Result<(), Error> {
        let head = store
            .head()?
            .ok_or_else(|| Error::Store("store has no HEAD".into()))?;
        let bytes = store.read_snapshot(&head)?;
        let envelope: SnapshotEnvelope = serde_json::from_slice(&bytes)?;
        let (project, migrated) = if envelope.schema_version == SCHEMA_VERSION {
            (envelope.project, false)
        } else {
            (
                crate::migration::migrate_to_current(envelope.schema_version, envelope.project)?,
                true,
            )
        };
        project.validate_references()?;
        project.check_id_watermark()?;
        let recording_retirements = RecordingRetirementLedger::read(store, project.project_id)?;
        recording_retirements.validate_project(&project)?;
        self.retire_revision_lease();
        self.recording_retirements = recording_retirements;
        self.pending_recording_retirements = None;
        self.live = project;
        self.live_revision = envelope.revision.0 + u64::from(migrated);
        self.live_provenance = if migrated {
            HistoryContentProvenance::unknown_baseline(
                &self.live,
                ProjectRevision(self.live_revision),
            )
        } else {
            HistoryContentProvenance::saved_baseline(
                &self.live,
                ProjectRevision(self.live_revision),
                SavedContentState {
                    revision: envelope.revision,
                    head: head.clone(),
                },
            )
        };
        self.saved = Some(SavedState {
            revision: envelope.revision,
            head,
        });
        self.undo.clear();
        self.redo.clear();
        self.generator
            .reseed(self.live.id_watermark.max(self.retirement_floor()));
        self.baseline_identity = ProjectBaselineIdentity(Arc::new(()));
        Ok(())
    }
}
