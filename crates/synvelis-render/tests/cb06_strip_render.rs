//! CB-06 × RCP-01/02 headless integration: `StripFields` variant branches,
//! canonical recipes, dependency invalidation, and verified artifact lookup.

use std::collections::{BTreeMap, BTreeSet};

use synvelis_project::control::ParameterRole;
use synvelis_project::controller::{Command, ProjectController};
use synvelis_project::diff::{ObjectKind, SemanticObjectRef};
use synvelis_project::id::{CounterIdGenerator, ProjectId};
use synvelis_project::ops::ProjectOp;
use synvelis_project::project::Project;
use synvelis_project::routing::{
    BusKind, ConnectionKind, PluginRef, PortDirection, PortOwner, PortRole, ProcessorBinding,
    SendTap,
};
use synvelis_project::snapshot::{ContentDigest, SnapshotCancel, SnapshotResolver};
use synvelis_project::store::SCHEMA_VERSION;
use synvelis_project::variant::{
    BranchContentRef, BranchContentStore, BranchEditOp, BranchEditOpIntent, BranchRevision,
    InMemoryBranchContentStore, StripDomainMask, StripField, StripFieldsAdapter, VariantError,
    VariantScope, edit_branch_op, fork_variant_set,
};
use synvelis_project::{
    BranchId, BusId, ChainId, ControlOwner, ParameterTargetId, ProcessorId,
    RENDER_INPUT_SCHEMA_VERSION, RenderBranchTarget, RenderInputError, RoutingConnectionId,
    SemanticPortId, SendId, StateCaptureQuality, StripId, TrackId, VariantSetId,
    resolve_render_project,
};
use synvelis_render::artifact::lookup::{
    CacheLookup, IntendedUse, LookupOutcome, TrustScope, lookup,
};
use synvelis_render::artifact::manifest::{
    ArtifactManifest, ArtifactPortSpec, ArtifactProvenance, ArtifactReproducibility, CodecClass,
    CodecDescriptor, RenderArtifactId,
};
use synvelis_render::artifact::publish::{
    ArtifactDraft, PublishExpectation, PublishOutcome, publish_artifact,
};
use synvelis_render::artifact::store::{ArtifactReference, InMemoryArtifactStore};
use synvelis_render::invalidation::{ChangedObject, classify_invalidation};
use synvelis_render::recipe::{
    ClockDependency, DenormalMode, FrameInterval, OutputContract, OutputPortContract, PcmFormat,
    RecipeKey, RecipeResolution, RenderBoundary, RenderPrecision, RenderRecipeV1, RendererProfile,
    ResolutionProvenance, TemporalDomain,
};
use synvelis_render::{
    DependencyEdgeKind, PluginStateEvidence, RecipeBranchPin, RecipeEnvironment, RecipeRequest,
    StaticExternalAssets, StaticPluginStates, resolve_recipe,
};

const RATE: u32 = 48_000;
const FRAMES: u64 = 1_024;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(283), "cb06-strip-render"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    let rev = c.live_revision();
    c.apply(Command {
        expected_revision: rev,
        op,
    })
    .unwrap();
}

fn port_of(
    project: &Project,
    owner: PortOwner,
    direction: PortDirection,
    role: PortRole,
) -> SemanticPortId {
    project
        .routing
        .ports
        .values()
        .find(|port| port.owner == owner && port.direction == direction && port.role == role)
        .map_or_else(
            || panic!("missing {role:?} {direction:?} port for {owner:?}"),
            |port| port.id,
        )
}

fn master_input(project: &Project) -> SemanticPortId {
    let master = project.routing.master;
    let master_strip = project.routing.buses[&master].strip;
    port_of(
        project,
        PortOwner::Strip(master_strip),
        PortDirection::Input,
        PortRole::Main,
    )
}

#[derive(Copy, Clone)]
struct StripIds {
    strip: StripId,
    bus_strip: StripId,
    key_strip: StripId,
    send: SendId,
    feed: RoutingConnectionId,
    fader: ParameterTargetId,
    key_fader: ParameterTargetId,
}

fn strip_channel_param(
    project: &Project,
    strip: StripId,
    role: ParameterRole,
) -> ParameterTargetId {
    project
        .control
        .targets
        .iter()
        .find(|(_, target)| target.owner == ControlOwner::Strip(strip) && target.role == role)
        .map_or_else(
            || panic!("missing {role:?} target for strip {strip}"),
            |(id, _)| *id,
        )
}

fn add_scoped_strip(c: &mut ProjectController) -> (TrackId, StripId, ChainId, ProcessorId) {
    apply(
        c,
        ProjectOp::AddTrack {
            name: "strip".into(),
        },
    );
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fx1".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "cb06-fx".into(),
                version: "1.0".into(),
                capability_revision: 1,
            }),
            sidechain_input: true,
        },
    );
    let chain = c.live().routing.strips[&strip].chain;
    let fx1 = c.live().routing.chains[&chain].processors[0];
    (track, strip, chain, fx1)
}

fn add_return_bus(c: &mut ProjectController) -> (BusId, StripId) {
    apply(
        c,
        ProjectOp::AddBus {
            name: "return".into(),
            kind: BusKind::Return,
        },
    );
    let bus = c
        .live()
        .routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Return)
        .map(|b| b.id)
        .unwrap();
    (bus, c.live().routing.buses[&bus].strip)
}

fn add_key_strip(c: &mut ProjectController) -> (TrackId, StripId) {
    apply(c, ProjectOp::AddTrack { name: "key".into() });
    let key_track = *c.live().tracks.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::AddTrackStrip {
            track_id: key_track,
        },
    );
    (
        key_track,
        c.live().routing.strip_of_track(key_track).unwrap().id,
    )
}

fn wire_fixture(
    c: &mut ProjectController,
    strip: StripId,
    bus_strip: StripId,
    key_strip: StripId,
    fx1: ProcessorId,
) -> (SendId, RoutingConnectionId) {
    let strip_out = port_of(
        c.live(),
        PortOwner::Strip(strip),
        PortDirection::Output,
        PortRole::Main,
    );
    let bus_in = port_of(
        c.live(),
        PortOwner::Strip(bus_strip),
        PortDirection::Input,
        PortRole::Main,
    );
    apply(
        c,
        ProjectOp::AddSend {
            source: strip_out,
            destination: bus_in,
            tap: SendTap::PostFader,
            gain_target: None,
        },
    );
    let send = *c.live().routing.sends.keys().next_back().unwrap();
    let bus_out = port_of(
        c.live(),
        PortOwner::Strip(bus_strip),
        PortDirection::Output,
        PortRole::Main,
    );
    apply(
        c,
        ProjectOp::AddConnection {
            source: bus_out,
            destination: master_input(c.live()),
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    );
    let key_out = port_of(
        c.live(),
        PortOwner::Strip(key_strip),
        PortDirection::Output,
        PortRole::Main,
    );
    let fx_sc = port_of(
        c.live(),
        PortOwner::Processor(fx1),
        PortDirection::Input,
        PortRole::Sidechain,
    );
    apply(
        c,
        ProjectOp::AddConnection {
            source: key_out,
            destination: fx_sc,
            kind: ConnectionKind::Sidechain,
            channel_map: None,
        },
    );
    (
        send,
        *c.live().routing.connections.keys().next_back().unwrap(),
    )
}

fn strip_fixture(c: &mut ProjectController) -> StripIds {
    let (_track, strip, _chain, fx1) = add_scoped_strip(c);
    let (_bus, bus_strip) = add_return_bus(c);
    let (_key_track, key_strip) = add_key_strip(c);
    let (send, feed) = wire_fixture(c, strip, bus_strip, key_strip, fx1);
    let fader = strip_channel_param(c.live(), strip, ParameterRole::Fader);
    apply(
        c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let key_fader = strip_channel_param(c.live(), key_strip, ParameterRole::Fader);
    StripIds {
        strip,
        bus_strip,
        key_strip,
        send,
        feed,
        fader,
        key_fader,
    }
}

struct Harness {
    controller: ProjectController,
    store: InMemoryBranchContentStore,
    resolver: SnapshotResolver,
    adapter: StripFieldsAdapter,
    ids: StripIds,
}

impl Harness {
    fn new() -> Self {
        let mut controller = controller();
        let ids = strip_fixture(&mut controller);
        Self {
            controller,
            store: InMemoryBranchContentStore::default(),
            resolver: SnapshotResolver::new(),
            adapter: StripFieldsAdapter::new(),
            ids,
        }
    }

    fn mask(fields: &[StripField]) -> StripDomainMask {
        StripDomainMask(BTreeSet::from_iter(fields.iter().copied()))
    }

    fn full_mask() -> StripDomainMask {
        Self::mask(&[
            StripField::Fader,
            StripField::Pan,
            StripField::Mute,
            StripField::Solo,
            StripField::Inserts,
            StripField::Sends,
            StripField::MainRoute,
            StripField::Sidechain,
            StripField::Bus,
        ])
    }

    fn scope(&self) -> VariantScope {
        VariantScope::StripFields {
            strip: self.ids.strip,
            fields: Self::full_mask(),
        }
    }

    fn fork_scope(&mut self, scope: VariantScope) -> (VariantSetId, BranchId, BranchId) {
        let r = fork_variant_set(
            &mut self.controller,
            &self.adapter,
            &mut self.store,
            &self.resolver,
            scope,
            &SnapshotCancel::default(),
        )
        .unwrap();
        (r.variant_set, r.adopted, r.candidate)
    }

    fn fork(&mut self) -> (VariantSetId, BranchId, BranchId) {
        let scope = self.scope();
        self.fork_scope(scope)
    }

    fn try_edit(
        &mut self,
        set: VariantSetId,
        branch: BranchId,
        op: ProjectOp,
    ) -> Result<(), VariantError> {
        let revision = self.branch_revision(set, branch);
        edit_branch_op(
            &mut self.controller,
            &self.adapter,
            &mut self.store,
            &BranchEditOpIntent {
                variant_set: set,
                branch,
                expected_branch_revision: revision,
                op: BranchEditOp::Project(op),
            },
        )
        .map(|_| ())
    }

    fn edit(&mut self, set: VariantSetId, branch: BranchId, op: ProjectOp) {
        self.try_edit(set, branch, op).unwrap();
    }

    fn branch_revision(&self, set: VariantSetId, branch: BranchId) -> BranchRevision {
        self.controller.live().variant_sets[&set].branches[&branch]
            .content
            .revision()
    }

    fn branch_content(&self, set: VariantSetId, branch: BranchId) -> BranchContentRef {
        self.controller.live().variant_sets[&set].branches[&branch]
            .content
            .clone()
    }

    fn target(&self, set: VariantSetId, branch: BranchId) -> RenderBranchTarget<'_> {
        RenderBranchTarget {
            variant_set: set,
            branch,
            store: &self.store,
        }
    }
}

struct BranchResolution {
    project: Project,
    resolution: RecipeResolution,
}

fn temporal() -> TemporalDomain {
    TemporalDomain {
        sample_rate_hz: RATE,
        channels: 2,
        format: PcmFormat::F32,
        interval: FrameInterval::new(0, FRAMES).unwrap(),
        preroll_frames: 0,
        warmup_frames: 0,
        tail_frames: 480,
        lookahead_frames: 64,
        pdc_frames: 32,
        clock: ClockDependency::None,
        loop_region: None,
        seek_boundaries: Vec::new(),
    }
}

fn renderer() -> RendererProfile {
    RendererProfile {
        renderer_id: "test-render".into(),
        renderer_version: "0".into(),
        compatibility_profile: ContentDigest::sha256(b"compat-v1"),
        precision: RenderPrecision::F32,
        backend: "offline".into(),
        seed: 0,
        denormal_mode: DenormalMode::Preserve,
    }
}

fn all_states(project: &Project) -> StaticPluginStates {
    StaticPluginStates(
        project
            .routing
            .processors
            .keys()
            .map(|id| {
                (
                    *id,
                    PluginStateEvidence {
                        digest: ContentDigest::sha256(id.to_tagged().as_bytes()),
                        quality: StateCaptureQuality::Quiescent,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>(),
    )
}

fn resolve_master(h: &Harness, set: VariantSetId, branch: BranchId) -> BranchResolution {
    let resolved =
        resolve_render_project(h.controller.live(), Some(h.target(set, branch))).unwrap();
    let pin = resolved.branch.clone().expect("branch pin");
    let project = resolved.project;
    let boundary = RenderBoundary::master(&project).expect("master boundary");
    let plugins = all_states(&project);
    let assets = StaticExternalAssets::default();
    let env = RecipeEnvironment {
        plugin_states: &plugins,
        external_assets: &assets,
    };
    let output = OutputContract {
        ports: boundary
            .ports
            .iter()
            .map(|p| OutputPortContract {
                port: *p,
                channels: 2,
                format: PcmFormat::F32,
            })
            .collect(),
    };
    let resolution = resolve_recipe(&RecipeRequest {
        project: &project,
        boundary,
        temporal: temporal(),
        renderer: renderer(),
        output,
        environment: &env,
        branch: Some(RecipeBranchPin {
            scope_digest: pin.scope_digest,
            shared_context_digest: pin.shared_context_digest,
        }),
        provenance: ResolutionProvenance {
            live_revision: Some(h.controller.live_revision().0),
            variant_set: Some(set),
            branch: Some(branch),
            branch_revision: Some(pin.branch_revision.raw()),
            payload_digest: pin.payload_digest,
            ..ResolutionProvenance::default()
        },
        project_schema_version: SCHEMA_VERSION,
        render_input_schema_version: RENDER_INPUT_SCHEMA_VERSION,
    });
    BranchResolution {
        project,
        resolution,
    }
}

fn key(resolution: &RecipeResolution) -> RecipeKey {
    match resolution {
        RecipeResolution::Resolved { key, .. } => *key,
        other => panic!("expected Resolved, got {other:?}"),
    }
}

fn recipe(resolution: &RecipeResolution) -> &RenderRecipeV1 {
    match resolution {
        RecipeResolution::Resolved { recipe, .. } => recipe,
        other => panic!("expected Resolved, got {other:?}"),
    }
}

fn object_ref(project: &Project, kind: ObjectKind, tagged_id: String) -> SemanticObjectRef {
    SemanticObjectRef {
        project_id: project.project_id,
        kind,
        stable_id: tagged_id,
        lineage: None,
    }
}

fn closure_digest(
    recipe: &RenderRecipeV1,
    project: &Project,
    kind: ObjectKind,
    tagged_id: String,
) -> ContentDigest {
    let object = object_ref(project, kind, tagged_id);
    recipe
        .closure
        .nodes
        .iter()
        .find(|node| node.object == object)
        .unwrap_or_else(|| panic!("missing closure node {object:?}"))
        .digest
}

fn target_base(project: &Project, target: ParameterTargetId) -> f64 {
    project.control.targets[&target].base
}

struct CorruptStore;

impl BranchContentStore for CorruptStore {
    fn put(&mut self, _digest: &ContentDigest, _bytes: &[u8]) -> Result<(), VariantError> {
        Ok(())
    }

    fn get(&self, _digest: &ContentDigest) -> Result<Option<Vec<u8>>, VariantError> {
        Ok(Some(b"corrupt payload".to_vec()))
    }
}

#[test]
fn cb_strip_rcp01_branch_pin_revalidates_payload_schema_and_reference() {
    let mut h = Harness::new();
    let (set, _adopted, candidate) = h.fork();
    h.edit(
        set,
        candidate,
        ProjectOp::SetParameterBase {
            target: h.ids.fader,
            value: 0.25,
        },
    );
    let content = h.branch_content(set, candidate);
    let BranchContentRef::Captured {
        revision,
        payload_digest,
        schema_version,
        ..
    } = content
    else {
        panic!("candidate must remain captured");
    };
    let resolved =
        resolve_render_project(h.controller.live(), Some(h.target(set, candidate))).unwrap();
    let pin = resolved.branch.expect("branch pin");
    assert_eq!(pin.payload_digest, Some(payload_digest));
    assert_eq!(pin.branch_revision, revision);
    assert_eq!(target_base(&resolved.project, h.ids.fader), 0.25);
    assert_eq!(target_base(h.controller.live(), h.ids.fader), 0.5);

    let resolved_recipe = resolve_master(&h, set, candidate);
    let RecipeResolution::Resolved {
        recipe, provenance, ..
    } = &resolved_recipe.resolution
    else {
        panic!("expected Resolved");
    };
    let recipe_pin = recipe.target.branch.as_ref().expect("recipe branch pin");
    assert_eq!(recipe_pin.scope_digest, pin.scope_digest);
    assert_eq!(recipe_pin.shared_context_digest, pin.shared_context_digest);
    assert_eq!(provenance.payload_digest, Some(payload_digest));
    assert_eq!(provenance.branch_revision, Some(revision.raw()));

    let corrupt = CorruptStore;
    let corrupt_target = RenderBranchTarget {
        variant_set: set,
        branch: candidate,
        store: &corrupt,
    };
    assert!(matches!(
        resolve_render_project(h.controller.live(), Some(corrupt_target)),
        Err(RenderInputError::Corrupt { .. })
    ));

    let mut schema_broken = h.controller.live().clone();
    let BranchContentRef::Captured {
        schema_version: stored_schema,
        ..
    } = &mut schema_broken
        .variant_sets
        .get_mut(&set)
        .unwrap()
        .branches
        .get_mut(&candidate)
        .unwrap()
        .content
    else {
        panic!("candidate must remain captured");
    };
    assert_eq!(*stored_schema, schema_version);
    *stored_schema = schema_version + 1;
    assert!(matches!(
        resolve_render_project(&schema_broken, Some(h.target(set, candidate))),
        Err(RenderInputError::Corrupt { .. })
    ));

    let missing_target = RenderBranchTarget {
        variant_set: set,
        branch: BranchId::new(999_999),
        store: &h.store,
    };
    assert!(matches!(
        resolve_render_project(h.controller.live(), Some(missing_target)),
        Err(RenderInputError::NotFound { .. })
    ));
}

#[test]
fn cb_strip_rcp02_scoped_edit_moves_candidate_recipe_not_live_or_foreign_strip() {
    let mut h = Harness::new();
    let (set, adopted, candidate) = h.fork();
    let before_candidate = resolve_master(&h, set, candidate);
    let before_adopted = resolve_master(&h, set, adopted);
    assert_eq!(
        key(&before_candidate.resolution),
        key(&before_adopted.resolution)
    );
    let fader_before = closure_digest(
        recipe(&before_candidate.resolution),
        &before_candidate.project,
        ObjectKind::ParameterTarget,
        h.ids.fader.to_tagged(),
    );
    let key_before = closure_digest(
        recipe(&before_candidate.resolution),
        &before_candidate.project,
        ObjectKind::ParameterTarget,
        h.ids.key_fader.to_tagged(),
    );
    h.edit(
        set,
        candidate,
        ProjectOp::SetParameterBase {
            target: h.ids.fader,
            value: 0.2,
        },
    );
    let after_candidate = resolve_master(&h, set, candidate);
    let after_adopted = resolve_master(&h, set, adopted);
    assert_ne!(
        key(&after_candidate.resolution),
        key(&before_candidate.resolution)
    );
    assert_eq!(
        key(&after_adopted.resolution),
        key(&before_adopted.resolution)
    );
    assert_eq!(target_base(&after_candidate.project, h.ids.fader), 0.2);
    assert_eq!(target_base(h.controller.live(), h.ids.fader), 0.5);
    let fader_after = closure_digest(
        recipe(&after_candidate.resolution),
        &after_candidate.project,
        ObjectKind::ParameterTarget,
        h.ids.fader.to_tagged(),
    );
    let key_after = closure_digest(
        recipe(&after_candidate.resolution),
        &after_candidate.project,
        ObjectKind::ParameterTarget,
        h.ids.key_fader.to_tagged(),
    );
    assert_ne!(fader_after, fader_before);
    assert_eq!(key_after, key_before);
    let candidate_pin = resolve_render_project(h.controller.live(), Some(h.target(set, candidate)))
        .unwrap()
        .branch
        .unwrap();
    let adopted_pin = resolve_render_project(h.controller.live(), Some(h.target(set, adopted)))
        .unwrap()
        .branch
        .unwrap();
    assert_eq!(
        candidate_pin.shared_context_digest,
        adopted_pin.shared_context_digest
    );
    assert_ne!(candidate_pin.scope_digest, adopted_pin.scope_digest);
}

#[test]
fn cb_strip_rcp03_boundary_inventory_is_typed_and_cross_scope_rewire_is_rejected() {
    let mut h = Harness::new();
    let deps = StripFieldsAdapter::boundary_dependencies(h.controller.live(), &h.scope()).unwrap();
    assert!(deps.iter().any(|dep| {
        dep.connection == h.ids.feed
            && dep.kind == ConnectionKind::Sidechain
            && !dep.source_in_scope
            && dep.destination_in_scope
    }));
    assert!(
        !deps
            .iter()
            .any(|dep| matches!(dep.kind, ConnectionKind::Send(_)))
    );
    assert!(!deps.iter().any(|dep| dep.kind == ConnectionKind::Main));
    let narrow_scope = VariantScope::StripFields {
        strip: h.ids.strip,
        fields: Harness::mask(&[StripField::Inserts]),
    };
    let narrow =
        StripFieldsAdapter::boundary_dependencies(h.controller.live(), &narrow_scope).unwrap();
    assert!(
        narrow
            .iter()
            .any(|dep| matches!(dep.kind, ConnectionKind::Send(_)))
    );
    assert!(narrow.iter().any(|dep| dep.kind == ConnectionKind::Main));
    assert!(
        narrow
            .iter()
            .any(|dep| dep.kind == ConnectionKind::Sidechain)
    );

    let (set, _adopted, candidate) = h.fork();
    let revision_before = h.branch_revision(set, candidate);
    for op in [
        ProjectOp::SetConnectionEnabled {
            connection_id: h.ids.feed,
            enabled: false,
        },
        ProjectOp::RemoveConnection {
            connection_id: h.ids.feed,
        },
        ProjectOp::SetParameterBase {
            target: h.ids.key_fader,
            value: 0.1,
        },
    ] {
        let err = h.try_edit(set, candidate, op).unwrap_err();
        assert!(
            matches!(
                err,
                VariantError::ScopeViolation { .. } | VariantError::Unsupported { .. }
            ),
            "cross-scope edit must be typed rejection, got {err:?}"
        );
    }
    assert_eq!(h.branch_revision(set, candidate), revision_before);
    h.edit(
        set,
        candidate,
        ProjectOp::SetSendTap {
            send_id: h.ids.send,
            tap: SendTap::PreFader,
        },
    );
    assert_ne!(h.branch_revision(set, candidate), revision_before);
}

#[test]
fn cb_strip_rcp04_verified_artifact_reuse_and_stale_are_recipe_typed() {
    let mut h = Harness::new();
    let (set, _adopted, candidate) = h.fork();
    let initial = resolve_master(&h, set, candidate);
    let initial_key = key(&initial.resolution);
    let mut store = InMemoryArtifactStore::new();
    publish_for(
        &mut store,
        initial_key,
        recipe(&initial.resolution),
        FRAMES,
        Some(ArtifactReference::LiveBranch {
            project_id: h.controller.live().project_id,
            variant_set: set,
            branch: candidate,
        }),
    );
    let span = FrameInterval::new(0, FRAMES).unwrap();
    let query = query_for(initial_key, recipe(&initial.resolution), span);
    let hit = lookup(&store, &query, &initial.resolution).unwrap();
    assert!(
        matches!(hit.outcome, LookupOutcome::EligibleExact { .. }),
        "same-semantics resolution must reuse the verified artifact: {:?}",
        hit.outcome
    );
    let re_resolved = resolve_master(&h, set, candidate);
    assert_eq!(key(&re_resolved.resolution), initial_key);
    let hit_again = lookup(&store, &query, &re_resolved.resolution).unwrap();
    assert!(matches!(
        hit_again.outcome,
        LookupOutcome::EligibleExact { .. }
    ));

    // Branch revision advances on a no-op write, but revision is provenance,
    // not acoustic identity: the key and the verified artifact stay reusable.
    h.edit(
        set,
        candidate,
        ProjectOp::SetParameterBase {
            target: h.ids.fader,
            value: 0.5,
        },
    );
    let noop = resolve_master(&h, set, candidate);
    assert_eq!(key(&noop.resolution), initial_key);
    let noop_hit = lookup(&store, &query, &noop.resolution).unwrap();
    assert!(matches!(
        noop_hit.outcome,
        LookupOutcome::EligibleExact { .. }
    ));

    h.edit(
        set,
        candidate,
        ProjectOp::SetSendTap {
            send_id: h.ids.send,
            tap: SendTap::PreFader,
        },
    );
    let edited = resolve_master(&h, set, candidate);
    let edited_key = key(&edited.resolution);
    assert_ne!(edited_key, initial_key);
    let old_query = query_for(initial_key, recipe(&edited.resolution), span);
    let stale = lookup(&store, &old_query, &edited.resolution).unwrap();
    assert!(
        matches!(stale.outcome, LookupOutcome::Stale),
        "semantic edit must not reuse the old key as Exact/Preview: {:?}",
        stale.outcome
    );
    let missing_query = query_for(edited_key, recipe(&edited.resolution), span);
    let missing = lookup(&store, &missing_query, &edited.resolution).unwrap();
    assert!(matches!(missing.outcome, LookupOutcome::Missing));
}

#[test]
fn cb_strip_rcp05_send_sidechain_closure_drives_temporal_invalidation_fail_closed() {
    let mut h = Harness::new();
    let (set, _adopted, candidate) = h.fork();
    let initial = resolve_master(&h, set, candidate);
    let initial_recipe = recipe(&initial.resolution);
    let send_object = object_ref(
        &initial.project,
        ObjectKind::SendConfig,
        h.ids.send.to_tagged(),
    );
    let key_strip_object = object_ref(
        &initial.project,
        ObjectKind::Strip,
        h.ids.key_strip.to_tagged(),
    );
    assert!(
        initial_recipe
            .closure
            .nodes
            .iter()
            .any(|n| n.object == send_object)
    );
    assert!(
        initial_recipe
            .closure
            .nodes
            .iter()
            .any(|n| n.object == key_strip_object)
    );
    assert!(
        initial_recipe
            .closure
            .edges
            .iter()
            .any(|edge| edge.kind == DependencyEdgeKind::Sidechain)
    );
    let interval = FrameInterval::new(100, 200).unwrap();
    let send_change = classify_invalidation(
        initial_recipe,
        &[ChangedObject {
            object: send_object.clone(),
            interval: Some(interval),
            temporal: false,
        }],
    );
    assert!(
        send_change
            .dirty_intervals
            .iter()
            .any(|dirty| dirty.start < 200 && dirty.end > 100),
        "send edit inside the closure must dirty the affected render interval"
    );
    let foreign_track = (0..10_000)
        .map(TrackId::new)
        .find(|id| !initial.project.tracks.contains_key(id))
        .unwrap();
    let foreign_object = object_ref(
        &initial.project,
        ObjectKind::Track,
        foreign_track.to_tagged(),
    );
    let foreign_change = classify_invalidation(
        initial_recipe,
        &[ChangedObject {
            object: foreign_object,
            interval: Some(interval),
            temporal: false,
        }],
    );
    assert_eq!(foreign_change.dirty_intervals, Vec::new());
    assert!(!foreign_change.full);

    h.edit(
        set,
        candidate,
        ProjectOp::SetSendTap {
            send_id: h.ids.send,
            tap: SendTap::PreFader,
        },
    );
    let edited = resolve_master(&h, set, candidate);
    assert_ne!(key(&edited.resolution), key(&initial.resolution));
}

#[test]
fn cb_strip_rcp06_shared_sidechain_upstream_moves_both_branch_keys_together() {
    let mut h = Harness::new();
    let (set, adopted, candidate) = h.fork();
    let before_candidate = resolve_master(&h, set, candidate);
    let before_adopted = resolve_master(&h, set, adopted);
    assert_eq!(
        key(&before_candidate.resolution),
        key(&before_adopted.resolution)
    );

    // The key strip is outside the StripFields scope but feeds the scoped
    // processor sidechain. A live shared-upstream edit must propagate to the
    // composed candidate view and to the adopted/live view alike.
    apply(
        &mut h.controller,
        ProjectOp::SetParameterBase {
            target: h.ids.key_fader,
            value: 0.15,
        },
    );

    let after_candidate = resolve_master(&h, set, candidate);
    let after_adopted = resolve_master(&h, set, adopted);
    assert_ne!(
        key(&after_candidate.resolution),
        key(&before_candidate.resolution)
    );
    assert_ne!(
        key(&after_adopted.resolution),
        key(&before_adopted.resolution)
    );
    assert_eq!(
        key(&after_candidate.resolution),
        key(&after_adopted.resolution)
    );
    assert_eq!(target_base(&after_candidate.project, h.ids.key_fader), 0.15);

    let candidate_pin = resolve_render_project(h.controller.live(), Some(h.target(set, candidate)))
        .unwrap()
        .branch
        .unwrap();
    let before_pin_scope = recipe(&before_candidate.resolution)
        .target
        .branch
        .as_ref()
        .unwrap()
        .scope_digest;
    assert_eq!(candidate_pin.scope_digest, before_pin_scope);
}

#[test]
fn cb_strip_rcp07_bus_strip_scope_uses_same_render_identity_contract() {
    let mut h = Harness::new();
    let bus_scope = VariantScope::StripFields {
        strip: h.ids.bus_strip,
        fields: Harness::full_mask(),
    };
    let (set, adopted, candidate) = h.fork_scope(bus_scope);
    let bus_fader = strip_channel_param(h.controller.live(), h.ids.bus_strip, ParameterRole::Fader);
    let before_candidate = resolve_master(&h, set, candidate);
    let before_adopted = resolve_master(&h, set, adopted);
    let initial_bus_base = target_base(h.controller.live(), bus_fader);
    assert_eq!(
        key(&before_candidate.resolution),
        key(&before_adopted.resolution)
    );

    h.edit(
        set,
        candidate,
        ProjectOp::SetParameterBase {
            target: bus_fader,
            value: 0.3,
        },
    );

    let after_candidate = resolve_master(&h, set, candidate);
    let after_adopted = resolve_master(&h, set, adopted);
    assert_ne!(
        key(&after_candidate.resolution),
        key(&before_candidate.resolution)
    );
    assert_eq!(
        key(&after_adopted.resolution),
        key(&before_adopted.resolution)
    );
    assert_eq!(target_base(&after_candidate.project, bus_fader), 0.3);
    assert_eq!(
        target_base(h.controller.live(), bus_fader),
        initial_bus_base
    );
}

fn wav_i16(frames: usize, sample: impl Fn(usize, usize) -> i16) -> Vec<u8> {
    let channels = 2u16;
    let block_align = channels * 2;
    let byte_rate = RATE * u32::from(block_align);
    let data_len = u32::try_from(frames * 2 * 2).expect("fixture fits u32");
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for f in 0..frames {
        for c in 0..2usize {
            out.extend_from_slice(&sample(f, c).to_le_bytes());
        }
    }
    out
}

fn blob(frames: u64) -> Vec<u8> {
    let frames_usize = usize::try_from(frames).unwrap();
    wav_i16(frames_usize, |f, c| {
        (((i32::try_from(f).unwrap() + i32::try_from(c).unwrap() * 7) % 97) as i16) * 100
    })
}

fn expect(frames: u64) -> PublishExpectation {
    PublishExpectation {
        frame_count: frames,
        sample_rate_hz: RATE,
        channels: 2,
        codec: "pcm".to_owned(),
        container: "wav".to_owned(),
    }
}

fn draft_for(key: RecipeKey, recipe: &RenderRecipeV1, frames: u64) -> ArtifactDraft {
    ArtifactDraft {
        recipe_key: key,
        target: recipe.target.clone(),
        snapshot: None,
        temporal: TemporalDomain {
            interval: FrameInterval::new(0, frames).unwrap(),
            ..temporal()
        },
        cut_frames: 0,
        latency_frames: 0,
        ports: recipe
            .output_contract
            .ports
            .iter()
            .map(|p| ArtifactPortSpec {
                port: p.port,
                channels: p.channels,
                channel_offset: 0,
                format: p.format,
            })
            .collect(),
        codec: CodecDescriptor {
            container: "wav".to_owned(),
            codec: "pcm".to_owned(),
            class: CodecClass::Lossless,
        },
        renderer: renderer(),
        reproducibility: ArtifactReproducibility::BitExactCertified,
        provenance: ArtifactProvenance {
            produced_by: "test/cb06-strip-render".to_owned(),
            job_id: None,
        },
        trust: None,
    }
}

fn publish_for(
    store: &mut InMemoryArtifactStore,
    key: RecipeKey,
    recipe: &RenderRecipeV1,
    frames: u64,
    reference: Option<ArtifactReference>,
) -> (RenderArtifactId, ArtifactManifest) {
    let draft = draft_for(key, recipe, frames);
    match publish_artifact(
        store,
        &draft,
        &blob(frames),
        &expect(frames),
        None,
        None,
        reference,
    ) {
        PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
        other => panic!("expected Published, got {other:?}"),
    }
}

fn query_for(key: RecipeKey, recipe: &RenderRecipeV1, span: FrameInterval) -> CacheLookup {
    CacheLookup {
        recipe_key: key,
        intended_use: IntendedUse::Exact,
        requested_span: span,
        required_ports: recipe.output_contract.ports.clone(),
        trust_scope: TrustScope::Local,
        compatibility_profile: ContentDigest::sha256(b"compat-v1"),
    }
}
