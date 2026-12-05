//! RCP-05 project-side branch render pin tests (synvelis#294;
//! `docs/test-specs/rcp-05-branch-render-view.md`).
//!
//! These tests pin the project/variant authority contract consumed by the
//! render projection. They do not place render-crate types in
//! `synvelis-project` and do not mutate writer behavior.

use synvelis_project::controller::{Command, ProjectController, ProjectRevision};
use synvelis_project::id::{CounterIdGenerator, ProjectId};
use synvelis_project::ops::ProjectOp;
use synvelis_project::placement::{
    ClipExtent, ClipPlacement, ClipPlayback, PlaybackMapping, TimeAnchor,
};
use synvelis_project::project::Project;
use synvelis_project::range::SourceRange;
use synvelis_project::render_input::{
    BranchRenderPin, RenderBranchTarget, RenderInputError, resolve_render_project,
};
use synvelis_project::snapshot::SnapshotResolver;
use synvelis_project::store::InMemoryStore;
use synvelis_project::time::{MediaDuration, MediaTimeValue, SourceFrame};
use synvelis_project::variant::{
    BranchEditIntent, FakeDomainAdapter, InMemoryBranchContentStore, VariantScope, edit_branch,
    fork_variant_set,
};
use synvelis_project::{BranchId, ClipId, LaneId, SourceId, SourceState, VariantSetId};

const RATE: u32 = 48_000;
const CLIP_FRAMES: u64 = 48_000;
const PROJECT_ID: u128 = 0x2940;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(PROJECT_ID), "rcp05-project"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    let rev = c.live_revision();
    c.apply(Command {
        expected_revision: rev,
        op,
    })
    .expect("project op")
}

fn media_clip_placement(start_frame: u64, end_frame: u64) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Absolute(
            MediaTimeValue::new(i64::try_from(start_frame).unwrap(), 1, RATE).unwrap(),
        ),
        extent: ClipExtent::Absolute(
            MediaDuration::new(i64::try_from(end_frame - start_frame).unwrap(), 1, RATE).unwrap(),
        ),
    }
}

fn natural_playback(frames: i64) -> ClipPlayback {
    ClipPlayback {
        source_region: SourceRange::try_new(
            SourceFrame::new(0).unwrap(),
            SourceFrame::new(frames).unwrap(),
        )
        .unwrap(),
        mapping: PlaybackMapping::Natural,
    }
}

fn sha(byte: u8) -> String {
    format!("sha256:{}", format!("{byte:02x}").repeat(32))
}

fn register_unreferenced_source(c: &mut ProjectController, seed: u8) -> SourceId {
    apply(c, ProjectOp::RegisterAsset { digest: sha(seed) });
    let asset = *c.live().assets.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: sha(seed),
        },
    );
    let source = *c.live().sources.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Verified,
        },
    );
    source
}

struct Fixture {
    controller: ProjectController,
    store: InMemoryBranchContentStore,
    adapter: FakeDomainAdapter,
    resolver: SnapshotResolver,
    source: SourceId,
    clip: ClipId,
}

fn base() -> Fixture {
    let mut c = controller();
    apply(&mut c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    apply(&mut c, ProjectOp::AddLane { track_id: track });
    let lane: LaneId = *c.live().tracks[&track].lane_ids.last().unwrap();
    apply(&mut c, ProjectOp::RegisterAsset { digest: sha(0xA1) });
    let asset = *c.live().assets.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: sha(0xA1),
        },
    );
    let source = *c.live().sources.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Verified,
        },
    );
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: media_clip_placement(0, CLIP_FRAMES),
            playback: natural_playback(i64::try_from(CLIP_FRAMES).unwrap()),
        },
    );
    let clip = *c.live().clips.keys().next_back().unwrap();
    Fixture {
        controller: c,
        store: InMemoryBranchContentStore::default(),
        adapter: FakeDomainAdapter::new(),
        resolver: SnapshotResolver::new(),
        source,
        clip,
    }
}

fn scope(clip: ClipId) -> VariantScope {
    VariantScope::AudioClip { clip }
}

fn fork(f: &mut Fixture) -> synvelis_project::variant::ForkReceipt {
    fork_variant_set(
        &mut f.controller,
        &f.adapter,
        &mut f.store,
        &f.resolver,
        scope(f.clip),
        &synvelis_project::snapshot::SnapshotCancel::new(),
    )
    .unwrap()
}

fn edit(f: &mut Fixture, set: VariantSetId, branch: BranchId, op: ProjectOp) {
    let expected = f.controller.live().variant_sets[&set].branches[&branch]
        .content
        .revision();
    edit_branch(
        &mut f.controller,
        &f.adapter,
        &mut f.store,
        &BranchEditIntent {
            variant_set: set,
            branch,
            expected_branch_revision: expected,
            op,
        },
    )
    .unwrap();
}

fn pin(f: &Fixture, set: VariantSetId, branch: BranchId) -> BranchRenderPin {
    let resolved = resolve_render_project(
        f.controller.live(),
        Some(RenderBranchTarget {
            variant_set: set,
            branch,
            store: &f.store,
        }),
    )
    .expect("branch render input");
    resolved.branch.expect("branch pin")
}

fn assert_project_read_only(f: &Fixture, op: impl FnOnce()) {
    let before = f.controller.live().clone();
    let store_before = (f.store.len(), format!("{:?}", f.store));
    op();
    assert_eq!(
        *f.controller.live(),
        before,
        "pin resolution mutated project"
    );
    assert_eq!(
        (f.store.len(), format!("{:?}", f.store)),
        store_before,
        "pin resolution mutated branch store"
    );
}

#[test]
fn rcp05_project_fork_pin_shares_acoustic_identity_but_not_authority() {
    let mut f = base();
    let receipt = fork(&mut f);
    let adopted = pin(&f, receipt.variant_set, receipt.adopted);
    let candidate = pin(&f, receipt.variant_set, receipt.candidate);
    assert_eq!(adopted.scope_digest, candidate.scope_digest);
    assert_eq!(
        adopted.shared_context_digest,
        candidate.shared_context_digest
    );
    assert_ne!(adopted.branch, candidate.branch);
    assert_ne!(adopted.payload_digest, candidate.payload_digest);
    assert_eq!(adopted.variant_set, candidate.variant_set);
    assert_project_read_only(&f, || {
        let _ = pin(&f, receipt.variant_set, receipt.candidate);
    });
}

#[test]
fn rcp05_project_scoped_edit_moves_target_scope_only() {
    let mut f = base();
    let receipt = fork(&mut f);
    let before_adopted = pin(&f, receipt.variant_set, receipt.adopted);
    let before_candidate = pin(&f, receipt.variant_set, receipt.candidate);
    let live_before = f.controller.live().clone();
    let clip = f.clip;
    edit(
        &mut f,
        receipt.variant_set,
        receipt.candidate,
        ProjectOp::SetClipMuted {
            clip_id: clip,
            muted: true,
        },
    );
    let adopted = pin(&f, receipt.variant_set, receipt.adopted);
    let candidate = pin(&f, receipt.variant_set, receipt.candidate);
    assert_ne!(candidate.scope_digest, before_candidate.scope_digest);
    assert_eq!(
        candidate.shared_context_digest,
        before_candidate.shared_context_digest
    );
    assert_eq!(adopted.scope_digest, before_adopted.scope_digest);
    assert_eq!(
        adopted.shared_context_digest,
        before_adopted.shared_context_digest
    );
    assert_eq!(
        f.controller.live().clips,
        live_before.clips,
        "candidate edit leaked into live"
    );
    assert_eq!(
        f.controller.live().sources,
        live_before.sources,
        "candidate edit leaked into sources"
    );
}

#[test]
fn rcp05_project_conservative_shared_digest_observes_unrelated_object() {
    let mut f = base();
    let unrelated = register_unreferenced_source(&mut f.controller, 0xC3);
    let receipt = fork(&mut f);
    let before = pin(&f, receipt.variant_set, receipt.adopted);
    apply(
        &mut f.controller,
        ProjectOp::SetSourceState {
            source_id: unrelated,
            state: SourceState::Committed,
        },
    );
    let after = pin(&f, receipt.variant_set, receipt.adopted);
    assert_eq!(after.scope_digest, before.scope_digest);
    assert_ne!(
        after.shared_context_digest, before.shared_context_digest,
        "conservative shared-context provenance must include unrelated objects"
    );
}

#[test]
fn rcp05_project_undo_redo_save_reload_re_resolve_pin() {
    let mut f = base();
    let receipt = fork(&mut f);
    let clip = f.clip;
    edit(
        &mut f,
        receipt.variant_set,
        receipt.candidate,
        ProjectOp::SetClipMuted {
            clip_id: clip,
            muted: true,
        },
    );
    let edited = pin(&f, receipt.variant_set, receipt.candidate);
    assert!(f.controller.undo().unwrap());
    let undone = pin(&f, receipt.variant_set, receipt.candidate);
    assert_ne!(undone.scope_digest, edited.scope_digest);
    assert!(f.controller.redo().unwrap());
    let redone = pin(&f, receipt.variant_set, receipt.candidate);
    assert_eq!(redone.scope_digest, edited.scope_digest);
    assert_eq!(redone.shared_context_digest, edited.shared_context_digest);

    let mut project_store = InMemoryStore::new();
    f.controller.save(&mut project_store).unwrap();
    let mut reloaded = ProjectController::new(
        Project::new(ProjectId::new(PROJECT_ID), "placeholder"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reloaded.load(&project_store).unwrap();
    let reloaded_fixture = Fixture {
        controller: reloaded,
        store: f.store.clone(),
        adapter: FakeDomainAdapter::new(),
        resolver: SnapshotResolver::new(),
        source: f.source,
        clip: f.clip,
    };
    let loaded = pin(&reloaded_fixture, receipt.variant_set, receipt.candidate);
    assert_eq!(loaded.scope_digest, redone.scope_digest);
    assert_eq!(loaded.shared_context_digest, redone.shared_context_digest);
    assert_eq!(loaded.payload_digest, redone.payload_digest);
}

#[test]
fn rcp05_project_missing_branch_payload_fails_closed_after_reload() {
    let mut f = base();
    let receipt = fork(&mut f);
    let mut project_store = InMemoryStore::new();
    f.controller.save(&mut project_store).unwrap();
    let mut reloaded = ProjectController::new(
        Project::new(ProjectId::new(PROJECT_ID), "placeholder"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reloaded.load(&project_store).unwrap();
    let empty = InMemoryBranchContentStore::default();
    let err = resolve_render_project(
        reloaded.live(),
        Some(RenderBranchTarget {
            variant_set: receipt.variant_set,
            branch: receipt.candidate,
            store: &empty,
        }),
    )
    .expect_err("missing branch payload must fail closed");
    assert!(
        matches!(err, RenderInputError::Corrupt { .. }),
        "got {err:?}"
    );
}

#[test]
fn rcp05_project_pin_is_recomputed_not_saved_derived_state() {
    let mut f = base();
    let receipt = fork(&mut f);
    let first = pin(&f, receipt.variant_set, receipt.candidate);
    assert_eq!(first.branch, receipt.candidate);
    assert_project_read_only(&f, || {
        let second = pin(&f, receipt.variant_set, receipt.candidate);
        assert_eq!(second.scope_digest, first.scope_digest);
        assert_eq!(second.shared_context_digest, first.shared_context_digest);
        assert_eq!(second.payload_digest, first.payload_digest);
    });
}
