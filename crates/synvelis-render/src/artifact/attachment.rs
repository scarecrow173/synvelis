//! A cache hit is not authority to bind a late result to the active branch.
//! Artifact admission and branch attachment are distinct non-RT operations.
use std::sync::Arc;

use synvelis_project::{
    ProjectController, render_input::RenderBranchTarget, snapshot::SnapshotIdentity,
};

use super::{
    lookup::{
        BranchArtifactProjection, BranchRenderAuthority, BranchRenderContextIdentity,
        BranchRenderCoverage, BranchRenderProjectionError, BranchRenderProjectionRequest,
        IntendedUse, TrustScope, resolve_branch_render_view,
    },
    manifest::RenderArtifactId,
    store::{ArtifactReference, ArtifactStore, RefState},
};
use crate::recipe::{FrameInterval, OutputPortContract, RecipeKey, RecipeResolution};

/// Controller-side inputs. Supply the current locator on **each** call, not
/// the request's old copy. No mutable project or VCS handle is accepted.
pub struct AttachmentTarget<'a> {
    /// Live authority. The projection must not claim any other revision.
    pub controller: &'a ProjectController,
    /// Branch content resolver for this branch and set.
    pub branch: RenderBranchTarget<'a>,
    /// Current immutable capture, including its exact origin, generation and locator.
    pub snapshot: &'a SnapshotIdentity,
    /// Boundary, evidence and access policy for this call.
    pub projection: &'a BranchRenderProjectionRequest<'a>,
}

#[derive(PartialEq)]
struct Binding {
    authority: BranchRenderAuthority,
    context: BranchRenderContextIdentity,
    snapshot: SnapshotIdentity,
    key: RecipeKey,
    span: FrameInterval,
    ports: Vec<OutputPortContract>,
    scope: TrustScope,
}

impl AttachmentTarget<'_> {
    fn resolve(
        &self,
        store: &dyn ArtifactStore,
    ) -> Result<Option<(Binding, Option<RenderArtifactId>)>, BranchRenderProjectionError> {
        let p = self.projection;
        if self.controller.live_revision() != p.live_revision
            || self.controller.live().project_id != self.snapshot.project_id
            || self.snapshot.projection_version != p.project_schema_version
            || matches!(&self.snapshot.locator,synvelis_project::snapshot::FixedSnapshotLocator::Live{project_id,live_revision}
                 if *project_id!=self.snapshot.project_id || *live_revision!=p.live_revision)
            || p.intended_use != IntendedUse::Exact
            || p.required_ports.is_empty()
            || p.requested_span.start >= p.requested_span.end
        {
            return Ok(None);
        }
        let view = resolve_branch_render_view(self.controller.live(), self.branch, store, p)?;
        let (Some(context), RecipeResolution::Resolved { key, .. }) = (view.context, view.recipe)
        else {
            return Ok(None);
        };
        let exact = match view.artifact {
            BranchArtifactProjection::Evaluated {
                coverage: BranchRenderCoverage::Exact { artifact },
                ..
            } => Some(artifact),
            _ => None,
        };
        Ok(Some((
            Binding {
                authority: view.authority,
                context,
                snapshot: self.snapshot.clone(),
                key,
                span: p.requested_span,
                ports: p.required_ports.clone(),
                scope: p.trust_scope,
            },
            exact,
        )))
    }
}

/// Proof of one attempt; cloning it does not create another attempt.
#[derive(Clone)]
pub struct AttachmentPin(Arc<Binding>);
impl AttachmentPin {
    /// Content address for independent rendering or artifact admission.
    #[must_use]
    pub fn recipe_key(&self) -> RecipeKey {
        self.0.key
    }
}

/// Result of checking a late completion. None of the negative outcomes
/// modify a reference or silently retarget the returned artifact.
#[derive(Debug, PartialEq, Eq)]
pub enum Attachment {
    /// One new active GC root.
    Attached,
    /// Already attached to this branch; no second write.
    Duplicate,
    /// Superseded request, different branch, revision, authority or context.
    Stale,
    /// The nominated result is not currently the verified exact selection.
    Ineligible,
}

/// One slot per live request. Publishing a blob never authorizes a root.
/// Cancellation only retires the attempt, not existing branch-owned roots.
#[derive(Default)]
pub struct AttachmentSlot {
    current: Option<AttachmentPin>,
    completed: Option<RenderArtifactId>,
}
impl AttachmentSlot {
    /// Retire this slot's current request, including in-flight callbacks.
    pub fn cancel(&mut self) {
        self.current = None;
        self.completed = None;
    }

    /// Replace an earlier attempt even if recipe and authority are identical.
    /// An unresolved, stale or preview-only request gets no pin.
    ///
    /// # Errors
    /// Projection or store read failure. No previous pin remains valid.
    pub fn begin(
        &mut self,
        target: &AttachmentTarget<'_>,
        store: &dyn ArtifactStore,
    ) -> Result<Option<AttachmentPin>, BranchRenderProjectionError> {
        self.cancel();
        let Some((binding, _)) = target.resolve(store)? else {
            return Ok(None);
        };
        let pin = AttachmentPin(Arc::new(binding));
        self.current = Some(pin.clone());
        Ok(Some(pin))
    }

    /// Re-resolve the current branch and the artifact store under the
    /// caller's exclusive store borrow. Never write an old branch's result
    /// merely because another branch has the same acoustic key.
    ///
    /// # Errors
    /// Projection/read failure or rejected store write. Failed writes do
    /// not consume the permit; an explicit retry rechecks all evidence.
    pub fn attach(
        &mut self,
        pin: &AttachmentPin,
        current: &AttachmentTarget<'_>,
        artifact: RenderArtifactId,
        store: &mut dyn ArtifactStore,
    ) -> Result<Attachment, BranchRenderProjectionError> {
        if !self
            .current
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(&p.0, &pin.0))
        {
            return Ok(Attachment::Stale);
        }
        let Some((binding, selected)) = current.resolve(store)? else {
            return Ok(Attachment::Stale);
        };
        if binding != *pin.0 {
            return Ok(Attachment::Stale);
        }
        if selected != Some(artifact) || self.completed.is_some_and(|id| id != artifact) {
            return Ok(Attachment::Ineligible);
        }
        let root = ArtifactReference::LiveBranch {
            project_id: binding.authority.project_id,
            variant_set: binding.authority.variant_set,
            branch: binding.authority.branch,
        };
        if store
            .references(&artifact)?
            .iter()
            .any(|r| r.reference == root && r.state == RefState::Active)
        {
            self.completed = Some(artifact);
            return Ok(Attachment::Duplicate);
        }
        if self.completed.is_some() {
            return Ok(Attachment::Stale);
        }
        store.attach_reference(&artifact, root)?;
        self.completed = Some(artifact);
        Ok(Attachment::Attached)
    }
}
