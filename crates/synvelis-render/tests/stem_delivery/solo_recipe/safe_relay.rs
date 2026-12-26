//! Selected named bounce of an already isolated static audio relay.
//! All samples come from deterministic synthetic fixtures, independently
//! evaluated here; no new transport/input/processor behavior is claimed.
use super::*;
use std::path::Path;
use synvelis_project::{
    AssetId, AutomationTimeScope, ClipExtent, ClipId, ClipPlacement, LaneId, MusicalDuration,
    MusicalTick, ParamMapping, ParameterTargetId, Project, SourceId, TimeAnchor, TrackId,
    ValueKind, diff::ObjectKind,
};
use synvelis_render::{RenderBoundary, UnsupportedReason};

const RATE: u32 = 48_000;
const SAFE_OFFSET: u64 = 3;
const SHARED_DRY: u64 = 29;
const LOCAL_DRY: u64 = 43;

struct NamedFixture {
    root: PathBuf,
    c: ProjectController,
    bus: BusId,
    safe: StripId,
    relay: StripId,
    explicit: StripId,
    relay_track: TrackId,
    safe_clip: ClipId,
    shared_dry: ClipId,
    local_dry: ClipId,
    shared_source: SourceId,
    local_source: SourceId,
    local_asset: AssetId,
    local_blob: PathBuf,
}

fn track_named(c: &ProjectController, name: &str) -> TrackId {
    c.live()
        .tracks
        .values()
        .find(|t| t.name == name)
        .unwrap()
        .id
}

fn strip_of(c: &ProjectController, track: TrackId) -> StripId {
    c.live().routing.strip_of_track(track).unwrap().id
}

fn target_of(c: &ProjectController, strip: StripId, role: ParameterRole) -> ParameterTargetId {
    c.live()
        .control
        .targets
        .values()
        .find(|target| target.owner == ControlOwner::Strip(strip) && target.role == role)
        .unwrap()
        .id
}

fn disable_outputs(c: &mut ProjectController, strip: StripId) {
    let port = bounce_port(c, strip, PortDirection::Output);
    let edges: Vec<_> = c
        .live()
        .routing
        .connections
        .values()
        .filter(|edge| edge.source == port && edge.enabled)
        .map(|edge| edge.id)
        .collect();
    for connection_id in edges {
        apply(
            c,
            ProjectOp::SetConnectionEnabled {
                connection_id,
                enabled: false,
            },
        );
    }
}

fn connect(c: &mut ProjectController, from: StripId, to: StripId) {
    let source = bounce_port(c, from, PortDirection::Output);
    let destination = bounce_port(c, to, PortDirection::Input);
    apply(
        c,
        ProjectOp::AddConnection {
            source,
            destination,
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    );
}

fn add_lane(c: &mut ProjectController, track_id: TrackId) -> LaneId {
    apply(c, ProjectOp::AddLane { track_id });
    *c.live().tracks[&track_id].lane_ids.last().unwrap()
}

fn strong_fixture(
    c: &mut ProjectController,
    root: &Path,
    name: &str,
    frames: usize,
) -> (SourceId, AssetId, PathBuf) {
    let bytes = write_fixture(&root.join(name), 2, RATE, frames).unwrap();
    let digest = ContentDigest::sha256(&bytes).to_string();
    let blob = root
        .join("media/blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap());
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::write(&blob, &bytes).unwrap();
    apply(
        c,
        ProjectOp::RegisterAsset {
            digest: digest.clone(),
        },
    );
    let asset_id = *c.live().assets.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: digest,
        },
    );
    let source_id = *c.live().sources.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::SetSourceState {
            source_id,
            state: SourceState::Verified,
        },
    );
    (source_id, asset_id, blob)
}

fn fixture(label: &str) -> NamedFixture {
    let (root, mut c, bus, _) = bounce_input(label);
    let safe_track = track_named(&c, "track-3");
    let explicit_track = track_named(&c, "track-17");
    let safe = strip_of(&c, safe_track);
    let explicit = strip_of(&c, explicit_track);
    let safe_clip = c.live().lanes[&c.live().tracks[&safe_track].lane_ids[0]].clip_ids[0];
    let shared_source = c.live().clips[&safe_clip].source_id;

    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "isolated relay".into(),
        },
    );
    let relay_track = *c.live().tracks.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::AddTrackStrip {
            track_id: relay_track,
        },
    );
    let relay = strip_of(&c, relay_track);
    let shared_lane = add_lane(&mut c, relay_track);
    let local_lane = add_lane(&mut c, relay_track);
    let shared_dry = add_clip(&mut c, shared_lane, shared_source, 0, 16, RATE, SHARED_DRY);
    // Different valid content identity (distinct WAV frame count) from
    // the already shared 64-frame upstream fixture.
    let (local_source, local_asset, local_blob) = strong_fixture(&mut c, &root, "dry.wav", 96);
    assert_ne!(local_source, shared_source);
    assert!(local_blob.is_file());
    let local_dry = add_clip(&mut c, local_lane, local_source, 0, 16, RATE, LOCAL_DRY);

    // Explicit-solo A remains on its ordinary Master route, not on the
    // named bus. Safe C has only C→B→named bus→Master, so B's sole new
    // audio authority is its relay, not B's independent PCM.
    let bus_strip = c.live().routing.buses[&bus].strip;
    disable_outputs(&mut c, safe);
    disable_outputs(&mut c, relay);
    connect(&mut c, safe, relay);
    connect(&mut c, relay, bus_strip);
    // AddBus does not automatically route its output to Master. The
    // detached bounce fixture needs this actual path for SoloSafe law.
    let master_strip = c.live().routing.buses[&c.live().routing.master].strip;
    connect(&mut c, bus_strip, master_strip);
    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: safe,
            solo_safe: true,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: explicit,
            soloed: true,
        },
    );
    let audible = c.live().routing.audible_routes(&c.live().control);
    assert_eq!(
        audible.safe_relay_candidates().collect::<Vec<_>>(),
        vec![relay]
    );
    assert!(audible.relay_local_sources_excluded(relay));
    NamedFixture {
        root,
        c,
        bus,
        safe,
        relay,
        explicit,
        relay_track,
        safe_clip,
        shared_dry,
        local_dry,
        shared_source,
        local_source,
        local_asset,
        local_blob,
    }
}

impl NamedFixture {
    fn seal(&self) -> SealedBounceAudio {
        let snapshot = freeze(&self.c, &self.root);
        let request = bounce_request(&self.c, self.bus);
        let audio = seal_bus_bounce(&snapshot, request, &ExportJob::new()).unwrap();
        assert_eq!(audio.evidence().snapshot, snapshot.ids);
        assert_eq!(
            audio.evidence().recipe.key().unwrap(),
            audio.evidence().recipe_key
        );
        assert_eq!(self.c.live(), &snapshot.project);
        assert_eq!(self.c.live_revision(), request.revision);
        audio
    }

    fn offset(&mut self, clip_id: ClipId, offset: u64) {
        apply(
            &mut self.c,
            ProjectOp::SetClipPlayback {
                clip_id,
                playback: natural_playback(offset, 16),
            },
        );
    }

    fn undo_to(&mut self, expected: &SealedBounceAudio) {
        assert!(self.c.undo().unwrap());
        assert_same_audio_key(&self.seal(), expected);
    }
}

fn pcm(offsets: &[u64], relay_gain: f32) -> Vec<u8> {
    (4..9)
        .flat_map(|frame| {
            (0..2).flat_map(move |channel| {
                let sum: f32 = offsets
                    .iter()
                    .map(|offset| {
                        fixture_sample_f32(channel, usize::try_from(frame + *offset).unwrap())
                    })
                    .sum();
                // B and the selected bus are the actual post-fader path. Fixture
                // values and gains are dyadic, so this is an independent exact
                // sample oracle regardless of summation order.
                (sum * relay_gain * 0.5).to_le_bytes()
            })
        })
        .collect()
}

fn assert_pcm(actual: &SealedBounceAudio, offsets: &[u64], gain: f32) {
    let expected = pcm(offsets, gain);
    assert_eq!(bounce_wav_data(actual.wav_bytes()), expected);
    assert!(expected.iter().any(|byte| *byte != 0));
    assert_eq!(
        actual.evidence().pcm_sha256,
        <[u8; 32]>::from(Sha256::digest(&expected))
    );
}

fn assert_same_audio_key(actual: &SealedBounceAudio, expected: &SealedBounceAudio) {
    assert_eq!(actual.wav_bytes(), expected.wav_bytes());
    assert_eq!(actual.evidence().recipe_key, expected.evidence().recipe_key);
}

fn assert_changed_audio_key(actual: &SealedBounceAudio, expected: &SealedBounceAudio) {
    assert_ne!(actual.evidence().pcm_sha256, expected.evidence().pcm_sha256);
    assert_ne!(actual.evidence().recipe_key, expected.evidence().recipe_key);
}

fn has_node(audio: &SealedBounceAudio, kind: ObjectKind, stable_id: &str) -> bool {
    audio
        .evidence()
        .recipe
        .closure
        .nodes
        .iter()
        .any(|node| node.object.kind == kind && node.object.stable_id == stable_id)
}

fn assert_isolated_closure(f: &NamedFixture, audio: &SealedBounceAudio) {
    for (kind, id) in [
        (ObjectKind::Track, f.relay_track.to_tagged()),
        (ObjectKind::Strip, f.relay.to_tagged()),
        (ObjectKind::Clip, f.safe_clip.to_tagged()),
        (ObjectKind::MediaSource, f.shared_source.to_tagged()),
    ] {
        assert!(has_node(audio, kind, &id), "missing actual dependency {id}");
    }
    for (kind, id) in [
        (ObjectKind::Clip, f.shared_dry.to_tagged()),
        (ObjectKind::Clip, f.local_dry.to_tagged()),
        (ObjectKind::MediaSource, f.local_source.to_tagged()),
        (ObjectKind::Asset, f.local_asset.to_tagged()),
    ] {
        assert!(
            !has_node(audio, kind, &id),
            "fictional local dependency {id}"
        );
    }
    for clip in [f.shared_dry, f.local_dry] {
        let lane = f.c.live().clips[&clip].lane_id;
        assert!(!has_node(audio, ObjectKind::Lane, &lane.to_tagged()));
    }
    let edges = &audio.evidence().recipe.closure.edges;
    assert!(edges.iter().any(|edge| {
        edge.from.kind == ObjectKind::Track
            && edge.from.stable_id == f.relay_track.to_tagged()
            && edge.to.kind == ObjectKind::Strip
            && edge.to.stable_id == f.relay.to_tagged()
            && edge.detail["relay_local_source_v1"] == "excluded"
    }));
    assert!(
        edges
            .iter()
            .any(|edge| edge.detail["route_audible_v1"] == true)
    );
}

fn assert_local_replacement(f: &mut NamedFixture, baseline: &SealedBounceAudio) {
    let (replacement, asset, _) = strong_fixture(&mut f.c, &f.root, "different-dry.wav", 112);
    assert_ne!(asset, f.local_asset);
    let lane = f.c.live().clips[&f.local_dry].lane_id;
    apply(
        &mut f.c,
        ProjectOp::RemoveClip {
            clip_id: f.local_dry,
        },
    );
    let new_clip = add_clip(&mut f.c, lane, replacement, 0, 16, RATE, 57);
    let changed = f.seal();
    assert_same_audio_key(&changed, baseline);
    for (kind, id) in [
        (ObjectKind::Clip, new_clip.to_tagged()),
        (ObjectKind::MediaSource, replacement.to_tagged()),
        (ObjectKind::Asset, asset.to_tagged()),
    ] {
        assert!(!has_node(&changed, kind, &id));
    }
    assert!(has_node(
        &changed,
        ObjectKind::MediaSource,
        &f.shared_source.to_tagged()
    ));
    // Undo only the placement edits. Unused imported media can remain
    // present; it does not become an acoustic dependency.
    assert!(f.c.undo().unwrap());
    f.undo_to(baseline);
}

#[test]
fn named_safe_relay_exact_omits_only_disconnected_local_sources() {
    let mut f = fixture("named-safe-relay-exact");
    let baseline = f.seal();
    assert_pcm(&baseline, &[SAFE_OFFSET], 1.0);
    assert_isolated_closure(&f, &baseline);

    // Local dry-only source changes, including the clip that shares
    // the supplier's source. No effect on actual WAV or recipe key.
    f.offset(f.local_dry, 47);
    f.offset(f.shared_dry, 33);
    let edited = f.seal();
    assert_same_audio_key(&edited, &baseline);
    assert_isolated_closure(&f, &edited);
    f.undo_to(&baseline);
    f.undo_to(&baseline);
    assert_local_replacement(&mut f, &baseline);

    // The actual upstream dependency remains, even though its source
    // also appears in an excluded playback.
    f.offset(f.safe_clip, 5);
    let upstream = f.seal();
    assert_pcm(&upstream, &[5], 1.0);
    assert_changed_audio_key(&upstream, &baseline);
    f.undo_to(&baseline);

    let fader = target_of(&f.c, f.relay, ParameterRole::Fader);
    apply(
        &mut f.c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );
    let relay_level = f.seal();
    assert_pcm(&relay_level, &[SAFE_OFFSET], 0.25);
    assert_changed_audio_key(&relay_level, &baseline);
    f.undo_to(&baseline);

    apply(
        &mut f.c,
        ProjectOp::SetStripSoloSafe {
            strip_id: f.safe,
            solo_safe: false,
        },
    );
    let muted_route = f.seal();
    assert_eq!(bounce_wav_data(muted_route.wav_bytes()), vec![0; 5 * 2 * 4]);
    assert_changed_audio_key(&muted_route, &baseline);
    f.undo_to(&baseline);

    for op in [
        ProjectOp::SetStripSoloSafe {
            strip_id: f.relay,
            solo_safe: true,
        },
        ProjectOp::SetStripSolo {
            strip_id: f.relay,
            soloed: true,
        },
    ] {
        apply(&mut f.c, op);
        let reenabled = f.seal();
        assert_pcm(&reenabled, &[SAFE_OFFSET, SHARED_DRY, LOCAL_DRY], 1.0);
        assert_changed_audio_key(&reenabled, &baseline);
        assert!(has_node(
            &reenabled,
            ObjectKind::Clip,
            &f.local_dry.to_tagged()
        ));
        assert!(has_node(
            &reenabled,
            ObjectKind::Asset,
            &f.local_asset.to_tagged()
        ));
        assert!(
            !reenabled
                .evidence()
                .recipe
                .closure
                .edges
                .iter()
                .any(|edge| { edge.detail.get("relay_local_source_v1").is_some() })
        );
        f.undo_to(&baseline);
    }
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn named_safe_relay_does_not_waive_actual_excluded_media_pin() {
    let f = fixture("named-safe-relay-missing");
    let baseline = f.seal();
    let saved = fs::read(&f.local_blob).unwrap();
    // Deliberately remove only this owned synthetic fixture blob; it is
    // omitted from the acoustic closure, not from current input admission.
    fs::remove_file(&f.local_blob).unwrap();
    let refused = seal_bus_bounce(
        &freeze(&f.c, &f.root),
        bounce_request(&f.c, f.bus),
        &ExportJob::new(),
    );
    fs::write(&f.local_blob, &saved).unwrap();
    assert!(
        matches!(refused, Err(StemError::Failed(ExportStage::Prepare, _))),
        "the actual disconnected local source must still pass media prepare"
    );
    assert_same_audio_key(&f.seal(), &baseline);
    fs::remove_dir_all(f.root).unwrap();
}

fn resolution(
    project: &Project,
    baseline: &SealedBounceAudio,
    port: SemanticPortId,
    renderer: RendererProfile,
) -> RecipeResolution {
    let recipe = &baseline.evidence().recipe;
    let mut output = recipe.output_contract.clone();
    output.ports[0].port = port;
    resolve_recipe(&RecipeRequest {
        project,
        boundary: RenderBoundary::new(vec![port]),
        temporal: recipe.temporal.clone(),
        renderer,
        output,
        environment: &RecipeEnvironment {
            plugin_states: &NoPluginStates,
            external_assets: &NoExternalAssets,
        },
        branch: None,
        provenance: ResolutionProvenance::default(),
        project_schema_version: synvelis_project::SCHEMA_VERSION,
        render_input_schema_version: synvelis_project::RENDER_INPUT_SCHEMA_VERSION,
    })
}

fn assert_unqualified(result: &RecipeResolution) {
    assert!(
        matches!(
            result,
            RecipeResolution::Unsupported { reason: UnsupportedReason::InputRejected { detail } }
                if detail.contains("unqualified solo-safe mixed track relay")
        ),
        "{result:?}"
    );
}

fn assert_current_unqualified(f: &NamedFixture, baseline: &SealedBounceAudio) {
    assert_unqualified(&resolution(
        f.c.live(),
        baseline,
        baseline.evidence().port,
        named_profile(),
    ));
}

#[test]
fn named_safe_relay_keeps_generic_master_and_nonstatic_refusal() {
    let mut f = fixture("named-safe-relay-guard");
    let baseline = f.seal();
    let renderer = RendererProfile {
        renderer_id: "generic-reference".into(),
        renderer_version: "1".into(),
        compatibility_profile: ContentDigest::sha256(b"generic-reference"),
        precision: RenderPrecision::F32,
        backend: "headless".into(),
        seed: 0,
        denormal_mode: DenormalMode::Preserve,
    };
    assert_unqualified(&resolution(
        f.c.live(),
        &baseline,
        baseline.evidence().port,
        renderer,
    ));

    // Existing exact static named profile is used below, not an
    // arbitrary caller-selected approximation.
    let named = named_profile();
    let RecipeResolution::Resolved { key, .. } = resolution(
        f.c.live(),
        &baseline,
        baseline.evidence().port,
        named.clone(),
    ) else {
        panic!("the exact named resolver must agree with the sealed recipe");
    };
    assert_eq!(key, baseline.evidence().recipe_key);
    let master = f.c.live().routing.buses[&f.c.live().routing.master].strip;
    let port = bounce_port(&f.c, master, PortDirection::Output);
    assert_unqualified(&resolution(f.c.live(), &baseline, port, named.clone()));

    let clip_id = f.local_dry;
    let mut looped = natural_playback(LOCAL_DRY, 16);
    looped.mapping = PlaybackMapping::Loop;
    apply(
        &mut f.c,
        ProjectOp::SetClipPlayback {
            clip_id,
            playback: looped,
        },
    );
    assert_current_unqualified(&f, &baseline);
    assert!(f.c.undo().unwrap());

    let target = target_of(&f.c, f.relay, ParameterRole::Fader);
    apply(&mut f.c, ProjectOp::AddAutomationLane { target });
    assert_current_unqualified(&f, &baseline);
    assert!(f.c.undo().unwrap());

    assert_clip_gain_guard(&mut f, &baseline);
    assert_imported_source_guard(&mut f, &baseline);

    // Mixed explicit authority: B also supplies A's explicit solo path.
    // The existing strip-local decision refuses that ambiguous mix.
    let relay = f.relay;
    let explicit = f.explicit;
    connect(&mut f.c, relay, explicit);
    let audible = f.c.live().routing.audible_routes(&f.c.live().control);
    assert!(audible.safe_relay_candidates().any(|strip| strip == relay));
    assert!(!audible.relay_local_sources_excluded(relay));
    assert_current_unqualified(&f, &baseline);
    f.undo_to(&baseline);

    fs::remove_dir_all(f.root).unwrap();
}

fn assert_clip_gain_guard(f: &mut NamedFixture, baseline: &SealedBounceAudio) {
    // New v34 local gain is a real model entity on an ordinary musical
    // clip, not an invalid snapshot manufactured to trigger validation.
    let lane = f.c.live().clips[&f.local_dry].lane_id;
    apply(
        &mut f.c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: f.local_source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(0)),
                extent: ClipExtent::Musical(MusicalDuration::new(1).unwrap()),
            },
            playback: natural_playback(0, 16),
        },
    );
    let clip = *f.c.live().clips.keys().next_back().unwrap();
    apply(
        &mut f.c,
        ProjectOp::AddParameterTarget {
            name: "local gain".into(),
            owner: ControlOwner::Clip(clip),
            role: ParameterRole::ClipGain,
            time_scope: AutomationTimeScope::ClipLocal,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    assert!(f.c.live().validate_references().is_ok());
    assert_current_unqualified(f, baseline);
    assert!(matches!(
        seal_bus_bounce(
            &freeze(&f.c, &f.root),
            bounce_request(&f.c, f.bus),
            &ExportJob::new()
        ),
        Err(StemError::Failed(ExportStage::Preflight, _))
    ));
    assert!(f.c.undo().unwrap());
    assert!(f.c.undo().unwrap());
}

fn assert_imported_source_guard(f: &mut NamedFixture, baseline: &SealedBounceAudio) {
    // A syntactically strong hash is not a verified source. Even a
    // disconnected local playback cannot widen the current gate.
    let digest = f.c.live().sources[&f.local_source].content_digest.clone();
    apply(
        &mut f.c,
        ProjectOp::RegisterSource {
            asset_id: f.local_asset,
            content_digest: digest,
        },
    );
    let source = *f.c.live().sources.keys().next_back().unwrap();
    assert_eq!(f.c.live().sources[&source].state, SourceState::Imported);
    let lane = f.c.live().clips[&f.local_dry].lane_id;
    let _clip = add_clip(&mut f.c, lane, source, 0, 16, RATE, 0);
    assert!(f.c.live().validate_references().is_ok());
    assert_current_unqualified(f, baseline);
    assert!(f.c.undo().unwrap());
    f.undo_to(baseline);
}

// The exact profile from seal_bus_bounce's existing code; actual
// bounce_request uses max_block=2. Keep direct resolver controls aligned
// with that entrance and its native temporal contract.
fn named_profile() -> RendererProfile {
    let mut bytes = b"synvelis/offline-post-fader-bounce/v1\0".to_vec();
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    RendererProfile {
        renderer_id: "synvelis-offline-post-fader-bounce".into(),
        renderer_version: env!("CARGO_PKG_VERSION").into(),
        compatibility_profile: ContentDigest::sha256(&bytes),
        precision: RenderPrecision::F32,
        backend: "ruviform-render-taps-sequential".into(),
        seed: 0,
        denormal_mode: DenormalMode::Preserve,
    }
}
