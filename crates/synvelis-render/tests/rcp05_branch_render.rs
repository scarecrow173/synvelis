//! RCP-05 branch render view headless projection tests (synvelis#294).
//!
//! These tests use public APIs only. They pin the read-only projection
//! contract: authority pins stay separate from acoustic recipe identity,
//! `Unknown`/`Unsupported` are not promoted to valid, artifact references
//! remain GC roots rather than validity proofs, and projection calls do
//! not mutate project, branch-content, artifact or blob state.

use synvelis_project::apply::ApplyApproval;
use synvelis_project::control::{ControlOwner, ParameterRole};
use synvelis_project::controller::{Command, ProjectController, ProjectRevision};
use synvelis_project::diff::{ObjectKind, SemanticObjectRef};
use synvelis_project::id::{CounterIdGenerator, ProjectId};
use synvelis_project::ops::ProjectOp;
use synvelis_project::placement::{
    ClipExtent, ClipPlacement, ClipPlayback, PlaybackMapping, TimeAnchor,
};
use synvelis_project::project::Project;
use synvelis_project::range::SourceRange;
use synvelis_project::snapshot::{ContentDigest, SnapshotCancel, SnapshotResolver};
use synvelis_project::store::{InMemoryStore, SCHEMA_VERSION};
use synvelis_project::time::{MediaDuration, MediaTimeValue, SourceFrame};
use synvelis_project::variant::{
    AdoptIntent, AdoptSources, BranchEditIntent, ComparisonOrchestrator, FakeDomainAdapter,
    InMemoryBranchContentStore, RuntimePublish, RuntimePublishEvidence, RuntimePublishRequest,
    RuntimePublishState, VariantScope, adopt_branch, edit_branch, fork_variant_set, scope_digest,
};
use synvelis_project::{
    BranchId, ClipId, RENDER_INPUT_SCHEMA_VERSION, SourceId, SourceState, StripId, VariantSetId,
    render_input::{RenderBranchTarget, resolve_render_project},
};
use synvelis_render::artifact::audition::{AuditionArtifactError, read_verified_audition_pair};
use synvelis_render::artifact::gc::{GcPolicy, sweep};
use synvelis_render::artifact::lookup::{
    BranchArtifactProjection, BranchRenderCoverage, BranchRenderProjectionRequest,
    BranchRenderView, FitRejection, IntendedUse, LookupOutcome, TrustScope,
    resolve_branch_render_view,
};
use synvelis_render::artifact::manifest::{
    ArtifactManifest, ArtifactPortSpec, ArtifactProvenance, ArtifactReproducibility, CodecClass,
    CodecDescriptor, RenderArtifactId, verify_manifest,
};
use synvelis_render::artifact::publish::{
    ArtifactDraft, PublishExpectation, PublishOutcome, publish_artifact,
};
use synvelis_render::artifact::store::{
    ArtifactReference, ArtifactStore, InMemoryArtifactStore, ReferenceRecord,
};
use synvelis_render::invalidation::{ChangedObject, InvalidationReason, classify_invalidation};
use synvelis_render::recipe::{
    ClockDependency, DenormalMode, FrameInterval, OutputContract, OutputPortContract, PcmFormat,
    RecipeKey, RecipeResolution, RenderBoundary, RenderPrecision, RenderRecipeV1, RendererProfile,
    TemporalDomain,
};
use synvelis_render::{NoExternalAssets, NoPluginStates, RecipeEnvironment};

const RATE: u32 = 48_000;
const CLIP_FRAMES: u64 = 48_000;
const PROJECT_ID: u128 = 0x294;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(PROJECT_ID), "rcp05"),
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

fn natural_playback(offset: i64, frames: i64) -> ClipPlayback {
    ClipPlayback {
        source_region: SourceRange::try_new(
            SourceFrame::new(offset).unwrap(),
            SourceFrame::new(offset + frames).unwrap(),
        )
        .unwrap(),
        mapping: PlaybackMapping::Natural,
    }
}

fn sha(byte: u8) -> String {
    format!("sha256:{}", format!("{byte:02x}").repeat(32))
}

struct TrackFixture {
    strip: StripId,
    source: SourceId,
    clip: ClipId,
}

fn base() -> (ProjectController, TrackFixture, ClipId) {
    let mut c = controller();
    apply(&mut c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = *c.live().routing.strips.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::AddLane { track_id: track });
    let lane = *c.live().tracks[&track].lane_ids.last().unwrap();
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
            playback: natural_playback(0, i64::try_from(CLIP_FRAMES).unwrap()),
        },
    );
    let clip = *c.live().clips.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::RegisterAsset { digest: sha(0xB2) });
    let asset_b = *c.live().assets.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::RegisterSource {
            asset_id: asset_b,
            content_digest: sha(0xB2),
        },
    );
    let source_b = *c.live().sources.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::SetSourceState {
            source_id: source_b,
            state: SourceState::Verified,
        },
    );
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source_b,
            placement: media_clip_placement(0, CLIP_FRAMES),
            playback: natural_playback(0, i64::try_from(CLIP_FRAMES).unwrap()),
        },
    );
    let shared_clip = *c.live().clips.keys().next_back().unwrap();
    (
        c,
        TrackFixture {
            strip,
            source,
            clip,
        },
        shared_clip,
    )
}

fn temporal() -> TemporalDomain {
    TemporalDomain {
        sample_rate_hz: RATE,
        channels: 2,
        format: PcmFormat::F32,
        interval: FrameInterval::new(0, CLIP_FRAMES).unwrap(),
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

fn output(boundary: &RenderBoundary) -> OutputContract {
    OutputContract {
        ports: boundary
            .ports
            .iter()
            .map(|p| OutputPortContract {
                port: *p,
                channels: 2,
                format: PcmFormat::F32,
            })
            .collect(),
    }
}

struct BranchFixture {
    controller: ProjectController,
    store: InMemoryBranchContentStore,
    adapter: FakeDomainAdapter,
    resolver: SnapshotResolver,
}

impl BranchFixture {
    fn new(c: ProjectController) -> Self {
        Self {
            controller: c,
            store: InMemoryBranchContentStore::default(),
            adapter: FakeDomainAdapter::new(),
            resolver: SnapshotResolver::new(),
        }
    }

    fn fork(&mut self, scope: VariantScope) -> synvelis_project::variant::ForkReceipt {
        fork_variant_set(
            &mut self.controller,
            &self.adapter,
            &mut self.store,
            &self.resolver,
            scope,
            &SnapshotCancel::new(),
        )
        .unwrap()
    }

    fn edit(&mut self, set: VariantSetId, branch: BranchId, op: ProjectOp) {
        let expected = self.controller.live().variant_sets[&set].branches[&branch]
            .content
            .revision();
        edit_branch(
            &mut self.controller,
            &self.adapter,
            &mut self.store,
            &BranchEditIntent {
                variant_set: set,
                branch,
                expected_branch_revision: expected,
                op,
            },
        )
        .unwrap();
    }

    fn target(&self, set: VariantSetId, branch: BranchId) -> RenderBranchTarget<'_> {
        RenderBranchTarget {
            variant_set: set,
            branch,
            store: &self.store,
        }
    }
}

static PLUGINS: NoPluginStates = NoPluginStates;
static ASSETS: NoExternalAssets = NoExternalAssets;

struct RenderFixture {
    boundary: RenderBoundary,
    output: OutputContract,
    env: RecipeEnvironment<'static>,
}

fn render_fixture(project: &Project) -> RenderFixture {
    let resolved = resolve_render_project(project, None).unwrap();
    let boundary = RenderBoundary::master(&resolved.project).unwrap();
    RenderFixture {
        output: output(&boundary),
        boundary,
        env: RecipeEnvironment {
            plugin_states: &PLUGINS,
            external_assets: &ASSETS,
        },
    }
}

fn request(
    rf: &RenderFixture,
    live_revision: ProjectRevision,
    span: FrameInterval,
) -> BranchRenderProjectionRequest<'_> {
    BranchRenderProjectionRequest {
        boundary: rf.boundary.clone(),
        temporal: temporal(),
        renderer: renderer(),
        output: rf.output.clone(),
        environment: &rf.env,
        live_revision,
        intended_use: IntendedUse::Exact,
        requested_span: span,
        required_ports: rf.output.ports.clone(),
        trust_scope: TrustScope::Local,
        project_schema_version: SCHEMA_VERSION,
        render_input_schema_version: RENDER_INPUT_SCHEMA_VERSION,
    }
}

fn view(
    fixture: &BranchFixture,
    artifacts: &dyn ArtifactStore,
    set: VariantSetId,
    branch: BranchId,
    req: &BranchRenderProjectionRequest<'_>,
) -> BranchRenderView {
    resolve_branch_render_view(
        fixture.controller.live(),
        fixture.target(set, branch),
        artifacts,
        req,
    )
    .expect("branch render view")
}

fn resolved_parts(view: &BranchRenderView) -> (&RenderRecipeV1, RecipeKey) {
    let RecipeResolution::Resolved { recipe, key, .. } = &view.recipe else {
        panic!("expected resolved recipe, got {:?}", view.recipe);
    };
    (recipe, *key)
}

fn evaluated(
    view: &BranchRenderView,
) -> (
    &synvelis_render::artifact::CacheLookupResult,
    &BranchRenderCoverage,
    &[synvelis_render::artifact::BranchArtifactReferenceState],
) {
    let BranchArtifactProjection::Evaluated {
        lookup,
        references,
        coverage,
    } = &view.artifact
    else {
        panic!("expected evaluated artifact projection");
    };
    (lookup, coverage, references)
}

fn sample(f: usize, c: usize) -> i16 {
    (((i32::try_from(f).unwrap() + i32::try_from(c).unwrap() * 7) % 97) as i16) * 100
}

fn wav_i16(frames: usize) -> Vec<u8> {
    let data_len = frames * 2 * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(u32::try_from(36 + data_len).unwrap()).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(u32::try_from(data_len).unwrap()).to_le_bytes());
    for f in 0..frames {
        for c in 0..2usize {
            out.extend_from_slice(&sample(f, c).to_le_bytes());
        }
    }
    out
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
            produced_by: "test/rcp05-branch-render".to_owned(),
            job_id: None,
        },
        trust: None,
    }
}

fn publish_for(
    store: &mut InMemoryArtifactStore,
    key: RecipeKey,
    recipe: &RenderRecipeV1,
    reference: Option<ArtifactReference>,
) -> (RenderArtifactId, ArtifactManifest) {
    let frames = CLIP_FRAMES;
    let draft = draft_for(key, recipe, frames);
    let bytes = wav_i16(usize::try_from(frames).unwrap());
    let expectation = PublishExpectation {
        frame_count: frames,
        sample_rate_hz: RATE,
        channels: 2,
        codec: "pcm".to_owned(),
        container: "wav".to_owned(),
    };
    match publish_artifact(store, &draft, &bytes, &expectation, None, None, reference) {
        PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
        other => panic!("expected Published, got {other:?}"),
    }
}

type ArtifactState = Vec<(
    RenderArtifactId,
    Vec<u8>,
    bool,
    u64,
    bool,
    Vec<ReferenceRecord>,
    Option<Vec<u8>>,
)>;

fn artifact_state(store: &InMemoryArtifactStore) -> ArtifactState {
    store
        .artifacts()
        .unwrap()
        .into_iter()
        .map(|record| {
            let manifest = verify_manifest(&record.id, &record.manifest_bytes).unwrap();
            let blob = store.read_blob(&manifest.content_digest).unwrap();
            let refs = store.references(&record.id).unwrap();
            (
                record.id,
                record.manifest_bytes,
                record.blob_present,
                record.published_tick,
                record.quarantined,
                refs,
                blob,
            )
        })
        .collect()
}

fn assert_read_only<T>(
    fixture: &BranchFixture,
    artifacts: &InMemoryArtifactStore,
    f: impl FnOnce() -> T,
) -> T {
    let project_before = fixture.controller.live().clone();
    let branch_before = (fixture.store.len(), format!("{:?}", fixture.store));
    let artifact_before = artifact_state(artifacts);
    let out = f();
    assert_eq!(
        *fixture.controller.live(),
        project_before,
        "projection mutated project"
    );
    assert_eq!(
        (fixture.store.len(), format!("{:?}", fixture.store)),
        branch_before,
        "projection mutated branch content store"
    );
    assert_eq!(
        artifact_state(artifacts),
        artifact_before,
        "projection mutated artifact store/blob/reference state"
    );
    out
}

fn branch_ref(set: VariantSetId, branch: BranchId) -> ArtifactReference {
    ArtifactReference::LiveBranch {
        project_id: ProjectId::new(PROJECT_ID),
        variant_set: set,
        branch,
    }
}

fn audio_scope(clip: ClipId) -> VariantScope {
    VariantScope::AudioClip { clip }
}

fn object_ref(project: &Project, kind: ObjectKind, tagged_id: String) -> SemanticObjectRef {
    SemanticObjectRef {
        project_id: project.project_id,
        kind,
        stable_id: tagged_id,
        lineage: None,
    }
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

fn strip_fader(fixture: &BranchFixture, strip: StripId) -> synvelis_project::ParameterTargetId {
    fixture
        .controller
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Fader
        })
        .map(|target| target.id)
        .expect("strip fader target")
}

#[test]
fn rcp05_fork_shares_recipe_artifact_and_keeps_reference_states_typed() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let candidate = receipt.candidate;
    let adopted = receipt.adopted;
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut artifacts = InMemoryArtifactStore::new();

    let first = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, adopted, &req)
    });
    let second = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, candidate, &req)
    });
    let (recipe, key) = resolved_parts(&first);
    let (_, candidate_key) = resolved_parts(&second);
    assert_eq!(
        key, candidate_key,
        "fork did not share acoustic recipe identity"
    );
    assert_ne!(first.authority.branch, second.authority.branch);
    assert_ne!(
        first.authority.payload_digest,
        second.authority.payload_digest
    );
    assert_eq!(first.context, second.context);

    let (artifact, _) = publish_for(&mut artifacts, key, recipe, Some(branch_ref(set, adopted)));
    artifacts
        .attach_reference(&artifact, branch_ref(set, candidate))
        .unwrap();
    let first = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, adopted, &req)
    });
    let second = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, candidate, &req)
    });
    for projection in [&first, &second] {
        let (lookup_result, coverage, references) = evaluated(projection);
        assert!(
            matches!(lookup_result.outcome, LookupOutcome::EligibleExact { artifact: id } if id == artifact)
        );
        assert!(
            matches!(coverage, BranchRenderCoverage::Exact { artifact: id } if *id == artifact)
        );
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].artifact, artifact);
        assert_eq!(references[0].references.len(), 2);
        assert!(references[0].references.iter().all(|record| matches!(
            record.state,
            synvelis_render::artifact::store::RefState::Active
        )));
        let branches = references[0]
            .references
            .iter()
            .map(|record| match &record.reference {
                ArtifactReference::LiveBranch { branch, .. } => *branch,
                other => panic!("unexpected reference {other:?}"),
            })
            .collect::<Vec<_>>();
        assert!(branches.contains(&adopted));
        assert!(branches.contains(&candidate));
    }
}

#[test]
fn rcp05_scoped_edit_moves_only_target_and_old_artifact_is_not_exact() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let candidate = receipt.candidate;
    let adopted = receipt.adopted;
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut artifacts = InMemoryArtifactStore::new();
    let before = view(&fixture, &artifacts, set, adopted, &req);
    let (recipe, before_key) = resolved_parts(&before);
    let (artifact, _) = publish_for(
        &mut artifacts,
        before_key,
        recipe,
        Some(branch_ref(set, adopted)),
    );
    let live_before = fixture.controller.live().clone();
    let adopted_before = before.clone();

    fixture.edit(
        set,
        candidate,
        ProjectOp::SetClipMuted {
            clip_id: fx.clip,
            muted: true,
        },
    );

    let edited = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, candidate, &req)
    });
    let sibling = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, adopted, &req)
    });
    let (_, edited_key) = resolved_parts(&edited);
    let (_, sibling_key) = resolved_parts(&sibling);
    assert_ne!(
        edited_key, before_key,
        "scoped edit did not move target key"
    );
    assert_eq!(sibling_key, before_key, "scoped edit invalidated sibling");
    assert_ne!(edited.context, before.context);
    assert_eq!(sibling.context, adopted_before.context);
    assert_eq!(
        fixture.controller.live().clips,
        live_before.clips,
        "branch edit leaked into live clips"
    );
    assert_eq!(
        fixture.controller.live().sources,
        live_before.sources,
        "branch edit leaked into live sources"
    );

    let (edited_lookup, edited_coverage, _) = evaluated(&edited);
    assert!(
        matches!(edited_lookup.outcome, LookupOutcome::Missing),
        "old artifact must not be current Exact: {:?}",
        edited_lookup.outcome
    );
    assert!(matches!(
        edited_coverage,
        BranchRenderCoverage::NotCovered { .. }
    ));
    let (sibling_lookup, sibling_coverage, _) = evaluated(&sibling);
    assert!(
        matches!(sibling_lookup.outcome, LookupOutcome::EligibleExact { artifact: id } if id == artifact)
    );
    assert!(
        matches!(sibling_coverage, BranchRenderCoverage::Exact { artifact: id } if *id == artifact)
    );
}

#[test]
fn rcp05_shared_upstream_edit_moves_both_dependent_branches() {
    let (c, fx, shared_clip) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let candidate = receipt.candidate;
    let adopted = receipt.adopted;
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let artifacts = InMemoryArtifactStore::new();
    let before_adopted = view(&fixture, &artifacts, set, adopted, &req);
    let before_candidate = view(&fixture, &artifacts, set, candidate, &req);

    apply(
        &mut fixture.controller,
        ProjectOp::SetClipMuted {
            clip_id: shared_clip,
            muted: true,
        },
    );
    let req_after = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let after_adopted = view(&fixture, &artifacts, set, adopted, &req_after);
    let after_candidate = view(&fixture, &artifacts, set, candidate, &req_after);
    let (_, before_key) = resolved_parts(&before_adopted);
    for (before, after) in [
        (&before_adopted, &after_adopted),
        (&before_candidate, &after_candidate),
    ] {
        let (before_recipe, _) = resolved_parts(before);
        let (after_recipe, after_key) = resolved_parts(after);
        assert_ne!(
            after_key, before_key,
            "shared upstream edit did not invalidate dependent branch"
        );
        let before_pin = before_recipe.target.branch.as_ref().unwrap();
        let after_pin = after_recipe.target.branch.as_ref().unwrap();
        assert_eq!(
            after_pin.scope_digest, before_pin.scope_digest,
            "shared edit must not rewrite scoped ownership provenance"
        );
        assert_ne!(
            after_pin.shared_context_digest, before_pin.shared_context_digest,
            "conservative shared provenance must observe the edit"
        );
        assert_ne!(after.context, before.context);
    }
    assert_eq!(
        resolved_parts(&after_adopted).1,
        resolved_parts(&after_candidate).1
    );
}

#[test]
fn rcp05_closure_out_unrelated_shared_edit_preserves_key_lookup_and_invalidation() {
    let (mut c, fx, _) = base();
    let unrelated = register_unreferenced_source(&mut c, 0xC3);
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let adopted = receipt.adopted;
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut artifacts = InMemoryArtifactStore::new();
    let before = view(&fixture, &artifacts, set, adopted, &req);
    let (recipe, before_key) = resolved_parts(&before);
    let unrelated_ref = object_ref(
        fixture.controller.live(),
        ObjectKind::MediaSource,
        unrelated.to_tagged(),
    );
    assert!(
        recipe
            .closure
            .nodes
            .iter()
            .all(|node| node.object != unrelated_ref),
        "unrelated fixture object entered the typed closure"
    );
    let (artifact, _) = publish_for(
        &mut artifacts,
        before_key,
        recipe,
        Some(branch_ref(set, adopted)),
    );

    apply(
        &mut fixture.controller,
        ProjectOp::SetSourceState {
            source_id: unrelated,
            state: SourceState::Committed,
        },
    );
    let rf_after = render_fixture(fixture.controller.live());
    let req_after = request(
        &rf_after,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let after = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, adopted, &req_after)
    });
    let (after_recipe, after_key) = resolved_parts(&after);
    assert!(
        after_recipe
            .closure
            .nodes
            .iter()
            .all(|node| node.object != unrelated_ref),
        "unrelated object entered the typed closure after edit"
    );
    assert_eq!(
        fixture.controller.live().sources[&unrelated].state,
        SourceState::Committed,
        "unrelated fixture edit was not applied"
    );
    assert_ne!(
        after.authority.live_revision, before.authority.live_revision,
        "live authority revision must observe the edit without becoming recipe identity"
    );
    let before_pin = recipe.target.branch.as_ref().unwrap();
    let after_pin = after_recipe.target.branch.as_ref().unwrap();
    assert_ne!(
        after_pin.shared_context_digest, before_pin.shared_context_digest,
        "fixture did not exercise the conservative broad shared digest"
    );
    assert_eq!(
        after_key, before_key,
        "closure-out unrelated shared edit moved RecipeKey"
    );
    assert_eq!(after_recipe.inputs_digest, recipe.inputs_digest);
    assert_eq!(after.context, before.context);

    let (lookup_result, coverage, _) = evaluated(&after);
    assert!(
        matches!(lookup_result.outcome, LookupOutcome::EligibleExact { artifact: id } if id == artifact),
        "unrelated edit prevented exact artifact reuse: {:?}",
        lookup_result.outcome
    );
    assert!(matches!(coverage, BranchRenderCoverage::Exact { artifact: id } if *id == artifact));

    let plan = classify_invalidation(
        after_recipe,
        &[ChangedObject {
            object: unrelated_ref,
            interval: None,
            temporal: false,
        }],
    );
    assert!(plan.affected_objects.is_empty());
    assert_eq!(plan.dirty_intervals, Vec::new());
    assert!(!plan.full);
}

#[test]
fn rcp05_closure_control_edit_invalidates_key_exact_reuse_and_temporal_plan() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let adopted = receipt.adopted;
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut artifacts = InMemoryArtifactStore::new();
    let before = view(&fixture, &artifacts, set, adopted, &req);
    let (recipe, before_key) = resolved_parts(&before);
    let fader = strip_fader(&fixture, fx.strip);
    let fader_ref = object_ref(
        fixture.controller.live(),
        ObjectKind::ParameterTarget,
        fader.to_tagged(),
    );
    assert!(
        recipe
            .closure
            .nodes
            .iter()
            .any(|node| node.object == fader_ref),
        "render-affecting control target missing from typed closure"
    );
    let (_artifact, _) = publish_for(
        &mut artifacts,
        before_key,
        recipe,
        Some(branch_ref(set, adopted)),
    );

    apply(
        &mut fixture.controller,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );
    let rf_after = render_fixture(fixture.controller.live());
    let req_after = request(
        &rf_after,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let after = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, adopted, &req_after)
    });
    let (after_recipe, after_key) = resolved_parts(&after);
    assert_ne!(
        after_key, before_key,
        "closure-in control edit did not move RecipeKey"
    );
    assert_ne!(after_recipe.inputs_digest, recipe.inputs_digest);
    assert_ne!(after.context, before.context);

    let (lookup_result, coverage, _) = evaluated(&after);
    assert!(
        matches!(lookup_result.outcome, LookupOutcome::Missing),
        "old artifact must not remain current Exact: {:?}",
        lookup_result.outcome
    );
    assert!(matches!(coverage, BranchRenderCoverage::NotCovered { .. }));

    let plan = classify_invalidation(
        after_recipe,
        &[ChangedObject {
            object: fader_ref,
            interval: None,
            temporal: false,
        }],
    );
    assert!(plan.full);
    assert!(plan.affected_objects.contains(&object_ref(
        fixture.controller.live(),
        ObjectKind::ParameterTarget,
        fader.to_tagged(),
    )));
    assert_eq!(plan.dirty_intervals, vec![after_recipe.temporal.interval]);
}

#[test]
fn rcp05_invalidation_uses_actual_extent_and_never_reuses_an_ambiguous_change() {
    let (mut c, fx, _) = base();
    let unrelated = register_unreferenced_source(&mut c, 0xC3);
    let live = c.live();
    let member = object_ref(live, ObjectKind::Clip, fx.clip.to_tagged());
    let foreign = object_ref(live, ObjectKind::MediaSource, unrelated.to_tagged());
    let mut fixture = BranchFixture::new(c);
    let fork = fixture.fork(audio_scope(fx.clip));
    let span = FrameInterval::new(0, CLIP_FRAMES).unwrap();
    let rf = render_fixture(fixture.controller.live());
    let req = request(&rf, fixture.controller.live_revision(), span);
    let artifacts = InMemoryArtifactStore::new();
    let projection = view(&fixture, &artifacts, fork.variant_set, fork.adopted, &req);
    let (recipe, _) = resolved_parts(&projection);
    let change = |object: &SemanticObjectRef, start: u64, end: u64| -> ChangedObject {
        serde_json::from_value(serde_json::json!({
            "object": object,
            "interval": { "start": start, "end": end },
        }))
        .unwrap()
    };

    // Empty and inverted extents are neither a known partial span nor a
    // reason to invalidate an unrelated source. Keep the original wire shape.
    for (start, end) in [(2_000, 2_000), (40_000, 2_000)] {
        let outside = classify_invalidation(recipe, &[change(&foreign, start, end)]);
        assert!(!outside.full);
        assert_eq!(outside.dirty_intervals, [] as [FrameInterval; 0]);
        assert!(outside.affected_objects.is_empty());
        let inside = classify_invalidation(recipe, &[change(&member, start, end)]);
        assert!(inside.full);
        assert_eq!(inside.dirty_intervals, [span]);
        assert!(inside.reasons.contains(&InvalidationReason::UnknownExtent));
    }

    // Canonical union, including lookahead/PDC/tail margins: a positive
    // one-frame hole at 24_000 must distinguish partial from full coverage.
    let first = change(&member, 0, 23_520);
    let partial = classify_invalidation(
        recipe,
        &[first.clone(), change(&member, 24_097, CLIP_FRAMES)],
    );
    assert!(!partial.full);
    assert_eq!(
        partial.dirty_intervals,
        [
            FrameInterval::new(0, 24_000).unwrap(),
            FrameInterval::new(24_001, CLIP_FRAMES).unwrap(),
        ]
    );
    let joined = classify_invalidation(recipe, &[first, change(&member, 24_096, CLIP_FRAMES)]);
    assert!(joined.full);
    assert_eq!(joined.dirty_intervals, [span]);
    assert!(!joined.reasons.contains(&InvalidationReason::UnknownExtent));
}

struct NoopRuntime;

impl RuntimePublish for NoopRuntime {
    fn publish(&self, _request: &RuntimePublishRequest) -> RuntimePublishEvidence {
        RuntimePublishEvidence {
            state: RuntimePublishState::NotRequested,
            detail: None,
        }
    }
}

#[test]
fn rcp05_undo_redo_save_reload_re_resolve_same_authority_state() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let candidate = receipt.candidate;
    let rf = render_fixture(fixture.controller.live());
    let mut artifacts = InMemoryArtifactStore::new();

    fixture.edit(
        set,
        candidate,
        ProjectOp::SetClipMuted {
            clip_id: fx.clip,
            muted: true,
        },
    );
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let edited = view(&fixture, &artifacts, set, candidate, &req);
    let (edited_recipe, edited_key) = resolved_parts(&edited);
    let (artifact, _) = publish_for(
        &mut artifacts,
        edited_key,
        edited_recipe,
        Some(branch_ref(set, candidate)),
    );
    let edited = view(&fixture, &artifacts, set, candidate, &req);
    assert!(
        matches!(evaluated(&edited).0.outcome, LookupOutcome::EligibleExact { artifact: id } if id == artifact)
    );

    assert!(
        fixture.controller.undo().unwrap(),
        "branch edit undo missing"
    );
    let req_undo = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let undone = view(&fixture, &artifacts, set, candidate, &req_undo);
    let (_, undone_key) = resolved_parts(&undone);
    assert_ne!(undone_key, edited_key);
    assert!(
        matches!(evaluated(&undone).0.outcome, LookupOutcome::Missing),
        "old artifact promoted after undo"
    );

    assert!(
        fixture.controller.redo().unwrap(),
        "branch edit redo missing"
    );
    let req_redo = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let redone = view(&fixture, &artifacts, set, candidate, &req_redo);
    let (_, redone_key) = resolved_parts(&redone);
    assert_eq!(redone_key, edited_key);
    assert!(
        matches!(evaluated(&redone).0.outcome, LookupOutcome::EligibleExact { artifact: id } if id == artifact)
    );

    let mut project_store = InMemoryStore::new();
    fixture.controller.save(&mut project_store).unwrap();
    let mut reloaded = ProjectController::new(
        Project::new(ProjectId::new(PROJECT_ID), "placeholder"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reloaded.load(&project_store).unwrap();
    let reloaded_fixture = BranchFixture {
        controller: reloaded,
        store: fixture.store.clone(),
        adapter: FakeDomainAdapter::new(),
        resolver: SnapshotResolver::new(),
    };
    let req_reload = request(
        &rf,
        reloaded_fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let reloaded_view = assert_read_only(&reloaded_fixture, &artifacts, || {
        view(&reloaded_fixture, &artifacts, set, candidate, &req_reload)
    });
    let (_, reloaded_key) = resolved_parts(&reloaded_view);
    assert_eq!(
        reloaded_key, edited_key,
        "save/reload did not re-resolve same acoustic identity"
    );
    assert_eq!(
        reloaded_view.authority.payload_digest,
        redone.authority.payload_digest
    );
    assert!(
        matches!(evaluated(&reloaded_view).0.outcome, LookupOutcome::EligibleExact { artifact: id } if id == artifact)
    );
}

#[test]
fn rcp05_active_and_pending_roots_keep_gc_and_release_collects_by_contract() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let candidate = receipt.candidate;
    let adopted = receipt.adopted;
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut artifacts = InMemoryArtifactStore::new();
    let initial = view(&fixture, &artifacts, set, adopted, &req);
    let (recipe, key) = resolved_parts(&initial);
    let (artifact, manifest) =
        publish_for(&mut artifacts, key, recipe, Some(branch_ref(set, adopted)));
    artifacts
        .attach_reference(&artifact, branch_ref(set, candidate))
        .unwrap();
    let source_digest_before = fixture.controller.live().sources[&fx.source]
        .content_digest
        .clone();
    let blob_digest = manifest.content_digest;

    artifacts.advance_clock(100_000);
    let report = sweep(&mut artifacts, &GcPolicy { grace_ticks: 0 }).unwrap();
    assert!(report.kept_reachable.contains(&artifact));

    artifacts
        .release_reference(&artifact, &branch_ref(set, adopted))
        .unwrap();
    let report = sweep(&mut artifacts, &GcPolicy { grace_ticks: 0 }).unwrap();
    assert!(
        report.kept_reachable.contains(&artifact),
        "candidate Active root did not retain artifact"
    );

    artifacts
        .pend_reference(&artifact, &branch_ref(set, candidate))
        .unwrap();
    let projected = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, candidate, &req)
    });
    let (_, coverage, references) = evaluated(&projected);
    assert!(matches!(coverage, BranchRenderCoverage::Exact { artifact: id } if *id == artifact));
    assert!(references[0].references.iter().any(|record| matches!(
        record.state,
        synvelis_render::artifact::store::RefState::Pending
    )));
    let report = sweep(&mut artifacts, &GcPolicy { grace_ticks: 0 }).unwrap();
    assert!(
        report.kept_reachable.contains(&artifact),
        "Pending root must conservatively retain artifact"
    );

    artifacts
        .release_reference(&artifact, &branch_ref(set, candidate))
        .unwrap();
    let report = sweep(&mut artifacts, &GcPolicy { grace_ticks: 0 }).unwrap();
    assert!(report.collected.contains(&artifact));
    assert!(artifacts.read_blob(&blob_digest).unwrap().is_none());
    assert_eq!(
        fixture.controller.live().sources[&fx.source].content_digest,
        source_digest_before,
        "artifact GC touched raw project source state"
    );
    let after = view(&fixture, &artifacts, set, candidate, &req);
    assert!(matches!(
        evaluated(&after).0.outcome,
        LookupOutcome::Missing
    ));
}

#[test]
fn rcp05_empty_and_reversed_lookup_spans_are_not_audio_coverage() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let fork = fixture.fork(audio_scope(fx.clip));
    let set = fork.variant_set;
    let branch = fork.candidate;
    let rf = render_fixture(fixture.controller.live());
    let mut req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut store = InMemoryArtifactStore::new();
    let initial = view(&fixture, &store, set, branch, &req);
    let (recipe, key) = resolved_parts(&initial);
    let (id, _) = publish_for(&mut store, key, recipe, Some(branch_ref(set, branch)));

    assert_read_only(&fixture, &store, || {
        for intent in [IntendedUse::Exact, IntendedUse::Preview] {
            req.intended_use = intent;
            for (start, end) in [(0, 0), (CLIP_FRAMES, CLIP_FRAMES), (23, 22), (u64::MAX, 0)] {
                // The public fields can be populated without calling the checked constructor.
                req.requested_span = FrameInterval { start, end };
                let projection = view(&fixture, &store, set, branch, &req);
                let (lookup, coverage, _) = evaluated(&projection);
                assert!(matches!(lookup.outcome, LookupOutcome::Unknown { .. }));
                assert!(matches!(coverage,BranchRenderCoverage::NotCovered{
                    artifact:Some(found),rejection:Some(FitRejection::InsufficientSpan)
                } if *found == id));
            }
            // The final single sample is covered, including for Preview;
            // rejecting malformed windows must not require a full-asset range.
            req.requested_span = FrameInterval::new(CLIP_FRAMES - 1, CLIP_FRAMES).unwrap();
            let projection = view(&fixture, &store, set, branch, &req);
            let (lookup, _, _) = evaluated(&projection);
            match intent {
                IntendedUse::Exact => assert!(
                    matches!(lookup.outcome,LookupOutcome::EligibleExact{artifact} if artifact==id)
                ),
                IntendedUse::Preview => assert!(
                    matches!(lookup.outcome,LookupOutcome::EligiblePreview{artifact} if artifact==id)
                ),
            }
        }
    });
}

#[test]
fn rcp05_branch_coverage_requires_an_identified_output_port() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let fork = fixture.fork(audio_scope(fx.clip));
    let (set, branch) = (fork.variant_set, fork.candidate);
    let rf = render_fixture(fixture.controller.live());
    let mut req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut store = InMemoryArtifactStore::new();
    let initial = view(&fixture, &store, set, branch, &req);
    let (recipe, key) = resolved_parts(&initial);
    let (id, _) = publish_for(&mut store, key, recipe, Some(branch_ref(set, branch)));
    assert_read_only(&fixture, &store, || {
        for intent in [IntendedUse::Exact, IntendedUse::Preview] {
            req.intended_use = intent;
            let ports = std::mem::take(&mut req.required_ports);
            let missing = view(&fixture, &store, set, branch, &req);
            let (lookup, coverage, _) = evaluated(&missing);
            assert!(matches!(lookup.outcome, LookupOutcome::Unknown { .. }));
            assert!(matches!(
                coverage,
                BranchRenderCoverage::NotCovered {
                    artifact: Some(found),
                    rejection: Some(FitRejection::PortContract)
                } if *found == id
            ));
            req.required_ports = ports;
            let named = view(&fixture, &store, set, branch, &req);
            match intent {
                IntendedUse::Exact => assert!(matches!(
                    evaluated(&named).1, BranchRenderCoverage::Exact { artifact } if *artifact == id
                )),
                IntendedUse::Preview => assert!(matches!(
                    evaluated(&named).1, BranchRenderCoverage::Preview { artifact, .. } if *artifact == id
                )),
            }
        }
    });
}

#[test]
fn rcp05_negative_oracles_never_promote_to_exact() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let candidate = receipt.candidate;
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut artifacts = InMemoryArtifactStore::new();
    let initial = view(&fixture, &artifacts, set, candidate, &req);
    let (recipe, key) = resolved_parts(&initial);
    let (artifact, _) = publish_for(
        &mut artifacts,
        key,
        recipe,
        Some(branch_ref(set, candidate)),
    );

    let short = FrameInterval::new(0, CLIP_FRAMES + 1).unwrap();
    let wide_req = request(&rf, fixture.controller.live_revision(), short);
    let wide = view(&fixture, &artifacts, set, candidate, &wide_req);
    let (_, wide_coverage, _) = evaluated(&wide);
    assert!(
        matches!(
            wide_coverage,
            BranchRenderCoverage::NotCovered {
                rejection: Some(FitRejection::InsufficientSpan),
                ..
            }
        ),
        "insufficient span was not typed: {wide_coverage:?}"
    );

    artifacts.quarantine(&artifact, "test corruption");
    let corrupt = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, candidate, &req)
    });
    assert!(matches!(
        evaluated(&corrupt).0.outcome,
        LookupOutcome::Corrupt
    ));
    assert!(matches!(
        evaluated(&corrupt).1,
        BranchRenderCoverage::NotCovered { .. }
    ));
}

#[test]
fn rcp05_adopt_is_single_cas_and_branch_pinned_reference_remains_resolvable() {
    let (c, fx, _) = base();
    let mut fixture = BranchFixture::new(c);
    let receipt = fixture.fork(audio_scope(fx.clip));
    let set = receipt.variant_set;
    let candidate = receipt.candidate;
    fixture.edit(
        set,
        candidate,
        ProjectOp::SetClipMuted {
            clip_id: fx.clip,
            muted: true,
        },
    );
    let rf = render_fixture(fixture.controller.live());
    let req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let mut artifacts = InMemoryArtifactStore::new();
    let before = view(&fixture, &artifacts, set, candidate, &req);
    let (recipe, key) = resolved_parts(&before);
    let (artifact, _) = publish_for(
        &mut artifacts,
        key,
        recipe,
        Some(branch_ref(set, candidate)),
    );
    let before_revision = fixture.controller.live_revision();
    let intent = AdoptIntent {
        variant_set: set,
        branch: candidate,
        expected_project_revision: before_revision,
        expected_branch_revision: fixture.controller.live().variant_sets[&set].branches[&candidate]
            .content
            .revision(),
        expected_scope_digest: scope_digest(fixture.controller.live(), &audio_scope(fx.clip))
            .unwrap(),
        approval: ApplyApproval {
            ticket: "approve".into(),
        },
    };
    let noop = NoopRuntime;
    let adopt = adopt_branch(
        &mut fixture.controller,
        &mut fixture.store,
        &AdoptSources {
            assets: None,
            plugins: None,
            runtime: &noop,
        },
        &intent,
    )
    .unwrap();
    assert!(adopt.project.committed);
    assert_eq!(
        adopt.after_revision.0,
        adopt.before_revision.0 + 1,
        "adopt was not exactly one project CAS"
    );

    let req_after = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    let after = assert_read_only(&fixture, &artifacts, || {
        view(&fixture, &artifacts, set, candidate, &req_after)
    });
    assert!(
        matches!(evaluated(&after).0.outcome, LookupOutcome::EligibleExact { artifact: id } if id == artifact)
    );
}

mod late_attachment {
    use super::{
        ArtifactStore, BranchFixture, BranchId, BranchRenderProjectionRequest, CLIP_FRAMES,
        ContentDigest, FrameInterval, InMemoryArtifactStore, PROJECT_ID, ProjectId, ProjectOp,
        SCHEMA_VERSION, TrustScope, VariantSetId, audio_scope, base, branch_ref, publish_for,
        render_fixture, request, resolved_parts, view,
    };
    use synvelis_project::snapshot::{FixedSnapshotLocator, SnapshotIdentity, SnapshotOrigin};
    use synvelis_render::artifact::attachment::{Attachment, AttachmentSlot, AttachmentTarget};

    fn identity(commit: &str) -> SnapshotIdentity {
        SnapshotIdentity {
            project_id: ProjectId::new(PROJECT_ID),
            source: SnapshotOrigin::VcsCommitted,
            locator: FixedSnapshotLocator::VcsCommitted {
                repository_id: "fixture".into(),
                fixed_revision: commit.into(),
                project_path: "project.json".into(),
            },
            // Deliberately the same bytes for two different immutable commits.
            digest: ContentDigest::sha256(b"same"),
            schema_version: SCHEMA_VERSION,
            projection_version: SCHEMA_VERSION,
            capture_generation: 4,
        }
    }
    fn target<'a>(
        fixture: &'a BranchFixture,
        set: VariantSetId,
        branch: BranchId,
        head: &'a SnapshotIdentity,
        projection: &'a BranchRenderProjectionRequest<'a>,
    ) -> AttachmentTarget<'a> {
        AttachmentTarget {
            controller: &fixture.controller,
            branch: fixture.target(set, branch),
            snapshot: head,
            projection,
        }
    }

    #[test]
    fn fork_identity_is_not_permission_and_late_results_never_retarget() {
        let (c, fx, _) = base();
        let mut f = BranchFixture::new(c);
        let fork = f.fork(audio_scope(fx.clip));
        let set = fork.variant_set;
        let rf = render_fixture(f.controller.live());
        let span = FrameInterval::new(0, CLIP_FRAMES).unwrap();
        let request_start = request(&rf, f.controller.live_revision(), span);
        let mut store = InMemoryArtifactStore::new();
        let mut slot = AttachmentSlot::default();
        let head = identity("c");
        let b = target(&f, set, fork.candidate, &head, &request_start);
        let pin = slot.begin(&b, &store).unwrap().unwrap();
        let before = view(&f, &store, set, fork.candidate, &request_start);
        let (recipe, key) = resolved_parts(&before);
        assert_eq!(pin.recipe_key(), key);
        let (artifact, _) = publish_for(&mut store, key, recipe, None);
        let adopted = target(&f, set, fork.adopted, &head, &request_start);
        assert_eq!(
            resolved_parts(&view(&f, &store, set, fork.adopted, &request_start)).1,
            key
        );
        assert_eq!(
            slot.attach(&pin, &adopted, artifact, &mut store).unwrap(),
            Attachment::Stale
        );
        let next = identity("d");
        let moved = target(&f, set, fork.candidate, &next, &request_start);
        assert_eq!(
            slot.attach(&pin, &moved, artifact, &mut store).unwrap(),
            Attachment::Stale
        );
        assert_eq!((head.clone(), next), (identity("c"), identity("d")));
        f.edit(
            set,
            fork.candidate,
            ProjectOp::SetClipMuted {
                clip_id: fx.clip,
                muted: true,
            },
        );
        let current = request(&rf, f.controller.live_revision(), span);
        let changed = target(&f, set, fork.candidate, &head, &current);
        assert_eq!(
            slot.attach(&pin, &changed, artifact, &mut store).unwrap(),
            Attachment::Stale
        );
        assert_eq!(store.references(&artifact).unwrap().len(), 0);
        assert_eq!(
            resolved_parts(&view(&f, &store, set, fork.adopted, &current)).1,
            key
        );
    }
    #[test]
    fn latest_attempt_rechecks_access_and_a_release_cannot_be_undone_by_replay() {
        let (c, fx, _) = base();
        let mut f = BranchFixture::new(c);
        let fork = f.fork(audio_scope(fx.clip));
        let (set, branch) = (fork.variant_set, fork.candidate);
        let rf = render_fixture(f.controller.live());
        let mut req = request(
            &rf,
            f.controller.live_revision(),
            FrameInterval::new(0, CLIP_FRAMES).unwrap(),
        );
        let mut store = InMemoryArtifactStore::new();
        let mut slot = AttachmentSlot::default();
        let head = identity("c");
        let b = target(&f, set, branch, &head, &req);
        let stale = slot.begin(&b, &store).unwrap().unwrap();
        let pin = slot.begin(&b, &store).unwrap().unwrap();
        let before = view(&f, &store, set, branch, &req);
        let (recipe, key) = resolved_parts(&before);
        let (artifact, _) = publish_for(&mut store, key, recipe, None);
        assert_eq!(
            slot.attach(&stale, &b, artifact, &mut store).unwrap(),
            Attachment::Stale
        );
        assert_eq!(
            slot.attach(&pin, &b, artifact, &mut store).unwrap(),
            Attachment::Attached
        );
        assert_eq!(
            slot.attach(&pin, &b, artifact, &mut store).unwrap(),
            Attachment::Duplicate
        );
        assert_eq!(store.references(&artifact).unwrap().len(), 1);
        store
            .release_reference(&artifact, &branch_ref(set, branch))
            .unwrap();
        assert_eq!(
            slot.attach(&pin, &b, artifact, &mut store).unwrap(),
            Attachment::Stale
        );
        req.trust_scope = TrustScope::Shared;
        let shared = target(&f, set, branch, &head, &req);
        let fresh = slot.begin(&shared, &store).unwrap().unwrap();
        assert_eq!(
            slot.attach(&fresh, &shared, artifact, &mut store).unwrap(),
            Attachment::Ineligible
        );
        slot.cancel();
        assert_eq!(
            slot.attach(&fresh, &shared, artifact, &mut store).unwrap(),
            Attachment::Stale
        );
    }

    #[test]
    fn display_only_revision_reuses_recipe_but_requires_new_authority() {
        let (controller, fx, _) = base();
        let mut fixture = BranchFixture::new(controller);
        let fork = fixture.fork(audio_scope(fx.clip));
        let (set, branch) = (fork.variant_set, fork.candidate);
        let rf = render_fixture(fixture.controller.live());
        let span = FrameInterval::new(0, CLIP_FRAMES).unwrap();
        let req = request(&rf, fixture.controller.live_revision(), span);
        let head = identity("original");
        let mut slot = AttachmentSlot::default();
        let mut store = InMemoryArtifactStore::new();
        let first = target(&fixture, set, branch, &head, &req);
        let stale = slot.begin(&first, &store).unwrap().unwrap();
        let before = view(&fixture, &store, set, branch, &req);
        let (recipe, key) = resolved_parts(&before);
        let (artifact, _) = publish_for(&mut store, key, recipe, None);
        super::apply(
            &mut fixture.controller,
            ProjectOp::SetProjectName {
                name: "new display title".into(),
            },
        );
        let updated = request(&rf, fixture.controller.live_revision(), span);
        let current = target(&fixture, set, branch, &head, &updated);
        assert_eq!(
            slot.attach(&stale, &current, artifact, &mut store).unwrap(),
            Attachment::Stale
        );
        let fresh = slot.begin(&current, &store).unwrap().unwrap();
        assert_eq!(fresh.recipe_key(), key);
        assert_eq!(
            slot.attach(&fresh, &current, artifact, &mut store).unwrap(),
            Attachment::Attached
        );
        store.quarantine(&artifact, "late corrupt report");
        assert_eq!(
            slot.attach(&fresh, &current, artifact, &mut store).unwrap(),
            Attachment::Ineligible
        );
    }
}

#[test]
fn exact_local_branch_artifacts_supply_verified_audition_pcm_without_writes() {
    let (controller, fx, _) = base();
    let mut fixture = BranchFixture::new(controller);
    let fork = fixture.fork(audio_scope(fx.clip));
    let (set, left, right) = (fork.variant_set, fork.adopted, fork.candidate);
    fixture.edit(
        set,
        right,
        ProjectOp::SetClipMuted {
            clip_id: fx.clip,
            muted: true,
        },
    );
    let live = fixture.controller.live();
    let rf = render_fixture(live);
    let mut req = request(
        &rf,
        fixture.controller.live_revision(),
        FrameInterval::new(0, CLIP_FRAMES).unwrap(),
    );
    req.temporal.tail_frames = 0;
    req.temporal.lookahead_frames = 0;
    req.temporal.pdc_frames = 0;
    let mut store = InMemoryArtifactStore::new();
    let orchestrator = ComparisonOrchestrator::new(0);
    let pins = [left, right].map(|branch| {
        orchestrator
            .pin_branch(live, &fixture.store, set, branch)
            .unwrap()
    });
    let branches = [
        (fixture.target(set, left), &pins[0]),
        (fixture.target(set, right), &pins[1]),
    ];

    let artifacts = [
        publish_audition_fixture(&fixture, &mut store, set, left, &req, false),
        publish_audition_fixture(&fixture, &mut store, set, right, &req, true),
    ];
    assert_ne!(artifacts[0], artifacts[1]);
    let both = assert_read_only(&fixture, &store, || {
        read_verified_audition_pair(live, branches, &store, &req).unwrap()
    });
    assert_eq!(both[0].artifact(), artifacts[0]);
    assert_eq!(both[1].artifact(), artifacts[1]);
    for channel in 0..2 {
        let frame = 63;
        assert_eq!(
            both[0].planes()[channel][frame],
            f32::from(sample(frame, channel)) / 32_768.0
        );
        assert_eq!(
            both[1].planes()[channel][frame],
            f32::from(sample(frame, channel) / 2) / 32_768.0
        );
    }
    let swapped = [branches[1], (branches[0].0, &pins[1])];
    assert!(matches!(
        read_verified_audition_pair(live, swapped, &store, &req),
        Err(AuditionArtifactError::Stale)
    ));
    req.requested_span = FrameInterval::new(1, CLIP_FRAMES).unwrap();
    assert!(matches!(
        read_verified_audition_pair(live, branches, &store, &req),
        Err(AuditionArtifactError::UnsupportedWindow)
    ));
    req.requested_span = req.temporal.interval;
    store.quarantine(&artifacts[1], "independent qualification");
    assert!(matches!(
        read_verified_audition_pair(live, branches, &store, &req),
        Err(AuditionArtifactError::Unavailable)
    ));
}

fn publish_audition_fixture(
    fixture: &BranchFixture,
    store: &mut InMemoryArtifactStore,
    set: VariantSetId,
    branch: BranchId,
    req: &BranchRenderProjectionRequest<'_>,
    quieter: bool,
) -> RenderArtifactId {
    let v = view(fixture, store, set, branch, req);
    let (recipe, key) = resolved_parts(&v);
    let mut draft = draft_for(key, recipe, CLIP_FRAMES);
    draft.temporal = req.temporal.clone();
    let mut bytes = wav_i16(usize::try_from(CLIP_FRAMES).unwrap());
    if quieter {
        let (samples, []) = bytes[44..].as_chunks_mut::<2>() else {
            panic!("fixture must contain whole PCM16 samples");
        };
        for sample in samples {
            *sample = (i16::from_le_bytes(*sample) / 2).to_le_bytes();
        }
    }
    match publish_artifact(
        store,
        &draft,
        &bytes,
        &PublishExpectation {
            frame_count: CLIP_FRAMES,
            sample_rate_hz: RATE,
            channels: 2,
            codec: "pcm".into(),
            container: "wav".into(),
        },
        None,
        None,
        None,
    ) {
        PublishOutcome::Published { artifact, .. } => artifact,
        other => panic!("expected Published, got {other:?}"),
    }
}
