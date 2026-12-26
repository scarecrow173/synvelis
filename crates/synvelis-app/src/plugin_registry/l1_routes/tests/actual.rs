//! Exact-lock fixture and production generic runner evidence. These tests
//! are deliberately ignored in the ordinary suite: the dedicated lane
//! provides explicit compiler-artifact paths and independent SHA-256 pins.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_plugin_core::{PluginHostMode, ProvenanceField};
use ruviform_plugin_host::{HostCommand, HostReply, PluginHandle};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::SynvelisApp;
use crate::composition::{
    ProductPluginComposition, ProductPluginRegistryRebuildError, ProductRoutingReattachPolicy,
    compose_product_routing_with_policy,
};
use crate::plugin_registry::{
    ExplicitPluginArtifact, ExplicitPluginRegistry, PluginArtifactFormat, PluginRegistryEntry,
};
use synvelis_player::{
    driver::PumpPolicy,
    fixture::{fixture_sample_f32, write_fixture},
    import::{ImportRequest, import_local},
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, MediaDuration, MediaTimeValue,
    PlaybackMapping, PluginRef, ProcessorBinding, ProcessorId, ProjectController, ProjectOp,
    RoutingActivationState, SourceFrame, SourceRange, TimeAnchor,
};

use super::super::{ProductL1RouteError, ProductL1Routes};

#[cfg(all(windows, feature = "real-os-scenario"))]
mod native_dock;

const BLOCK: usize = 256;
const LOOKAHEAD: usize = 2;
const SOURCE_FRAMES: usize = 16_384;
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "sv1869-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    artifact: ExplicitPluginArtifact,
    digest: String,
    runner: PathBuf,
    runner_digest: String,
    selected: PluginRegistryEntry,
    sibling: PluginRegistryEntry,
}

fn pinned_file(key: &str) -> (PathBuf, String) {
    let path = PathBuf::from(std::env::var_os(key).expect(key))
        .canonicalize()
        .unwrap();
    let digest_key = format!("{key}_SHA256");
    let expected = std::env::var(&digest_key).expect(&digest_key);
    let actual = format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap()));
    assert_eq!(actual, expected, "{key} actual artifact");
    (path, expected)
}

impl Fixture {
    fn new(format: PluginArtifactFormat) -> Self {
        let name = match format {
            PluginArtifactFormat::Vst3 => "test_stateful_single",
            PluginArtifactFormat::Clap => "test_stateful",
        };
        Self::new_named(format, name)
    }

    fn new_named(format: PluginArtifactFormat, name: &str) -> Self {
        let prefix = match format {
            PluginArtifactFormat::Vst3 => "VST3",
            PluginArtifactFormat::Clap => "CLAP",
        };
        let (path, digest) = pinned_file(&format!("SYNVELIS_L1_PROVISION_{prefix}_ARTIFACT"));
        let (runner, runner_digest) =
            pinned_file(&format!("SYNVELIS_L1_PROVISION_{prefix}_RUNNER"));
        let artifact = ExplicitPluginArtifact { format, path };
        let registry = ExplicitPluginRegistry::load([artifact.clone()]).unwrap();
        let entry = |name: &str| {
            registry
                .entries()
                .iter()
                .find(|entry| entry.descriptor.name == name)
                .unwrap()
                .clone()
        };
        let selected = entry(name);
        let sibling = entry("test_gain");
        Self {
            artifact,
            digest,
            runner,
            runner_digest,
            selected,
            sibling,
        }
    }

    fn row(&self) -> Value {
        json!({
            "format": self.artifact.format.as_str(),
            "descriptor": self.selected.descriptor.id,
            "artifact_sha256": self.digest,
            "runner": self.runner,
            "runner_sha256": self.runner_digest,
        })
    }

    fn config(&self) -> ProductL1Routes {
        parse(&self.row())
    }

    fn registry(&self) -> ExplicitPluginRegistry {
        ExplicitPluginRegistry::load([self.artifact.clone()]).unwrap()
    }

    fn policy(&self, routes: ProductL1Routes) -> ProductRoutingReattachPolicy {
        let artifact = self.artifact.clone();
        ProductRoutingReattachPolicy::new(move || {
            let registry = ExplicitPluginRegistry::load([artifact.clone()])
                .map_err(|error| ProductPluginRegistryRebuildError::new(error.to_string()))?;
            routes
                .compose(registry)
                .map_err(|error| ProductPluginRegistryRebuildError::new(error.to_string()))
        })
    }
}

fn parse(row: &Value) -> ProductL1Routes {
    ProductL1Routes::parse(&json!([row]).to_string()).unwrap()
}

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn add_audio_processor(
    app: &mut SynvelisApp,
    root: &Path,
    entry: &PluginRegistryEntry,
) -> ProcessorId {
    let wav = root.join("input.wav");
    write_fixture(&wav, 2, 48_000, SOURCE_FRAMES).unwrap();
    let controller = app.workspace_mut().session_mut().controller_mut();
    let imported = import_local(
        controller,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: root.join("bundle/media"),
            resume: None,
        },
    )
    .unwrap();
    apply(
        controller,
        ProjectOp::AddTrack {
            name: "L1 selected track".into(),
        },
    );
    let track = *controller.live().tracks.keys().next_back().unwrap();
    apply(controller, ProjectOp::AddTrackStrip { track_id: track });
    apply(controller, ProjectOp::AddLane { track_id: track });
    let lane = *controller.live().tracks[&track].lane_ids.last().unwrap();
    let strip = controller.live().routing.strip_of_track(track).unwrap().id;
    let frames = i64::try_from(SOURCE_FRAMES).unwrap();
    apply(
        controller,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: imported.commit.source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(frames, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(frames).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    apply(
        controller,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: entry.descriptor.name.into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: entry.descriptor.id.into(),
                version: entry.descriptor.version.into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    *controller
        .live()
        .routing
        .processors
        .keys()
        .next_back()
        .unwrap()
}

fn drive_pcm(
    app: &SynvelisApp,
    processor: ProcessorId,
    delay_blocks: usize,
) -> (u64, PluginHandle) {
    let engine = app.routing_engine.as_ref().unwrap();
    let planned = engine.receipt().unwrap();
    assert!(
        matches!(
            planned.state,
            RoutingActivationState::Published { .. } | RoutingActivationState::Active { .. }
        ),
        "actual selected L1 publication: {planned:?}"
    );
    let mut pcm = [Vec::new(), Vec::new()];
    for _ in 0..(LOOKAHEAD + 4) {
        // The real child is asynchronous. A short output, underrun or
        // replayed block fails the complete independent PCM oracle.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let step = engine.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(step.frames, BLOCK as u64);
        for (out, channel) in pcm.iter_mut().zip(step.pcm) {
            out.extend(channel);
        }
    }
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), (LOOKAHEAD + 4) * BLOCK);
        for (frame, sample) in plane.iter().enumerate() {
            let expected = frame
                .checked_sub(delay_blocks * BLOCK)
                .map_or(0.0, |source| fixture_sample_f32(channel, source));
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "ch {channel} frame {frame}"
            );
        }
    }
    let receipt = engine.receipt().unwrap();
    let RoutingActivationState::Active { generation, .. } = receipt.state else {
        panic!("actual product activation: {receipt:?}");
    };
    let endpoints = engine.plugin_state_handles(generation);
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].processor, processor);
    assert_eq!(engine.control_generation(), Some(generation));
    (generation, endpoints[0].handle)
}

fn assert_provenance(
    host: &mut ruviform_plugin_host::PluginHost,
    handle: PluginHandle,
    entry: &PluginRegistryEntry,
    digest: &str,
    mode: PluginHostMode,
) {
    let HostReply::Provenance { provenance } = host
        .execute(HostCommand::QueryProvenance { handle })
        .unwrap()
    else {
        panic!("actual host provenance");
    };
    assert_eq!(provenance.host_mode, ProvenanceField::host_observed(mode));
    assert_eq!(
        provenance.abi,
        ProvenanceField::host_observed(entry.format.as_str().to_owned())
    );
    assert_eq!(
        provenance.artifact,
        ProvenanceField::host_observed(ruviform_plugin_core::PluginArtifactIdentity::BinarySha256(
            digest.to_owned()
        ))
    );
    assert!(
        provenance
            .descriptor
            .value()
            .is_some_and(|row| row.matches(&entry.descriptor))
    );
    assert!(provenance.instance.value().is_some());
}

fn state_bytes(format: PluginArtifactFormat) -> Vec<u8> {
    let mut rfst = b"RFST".to_vec();
    rfst.extend_from_slice(&2u32.to_le_bytes());
    rfst.extend_from_slice(&1.0_f64.to_le_bytes());
    let checksum = rfst.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    });
    rfst.extend_from_slice(&checksum.to_le_bytes());
    match format {
        PluginArtifactFormat::Clap => rfst,
        PluginArtifactFormat::Vst3 => {
            // Single-component VST3 state: component byte count + state
            // plus zero controller-byte count.
            let mut opaque = 20u32.to_le_bytes().to_vec();
            opaque.extend_from_slice(&rfst);
            opaque.extend_from_slice(&0u32.to_le_bytes());
            opaque
        }
    }
}

fn assert_state_on_save(app: &mut SynvelisApp, bundle: &Path, generation: u64, expected: &[u8]) {
    let info = app.project_save().unwrap();
    let report = &info["plugin_state"];
    assert_eq!(report["status"], "published", "{report}");
    assert_eq!(report["capture_generation"].as_u64(), Some(generation));
    assert_eq!(report["project_revision"], info["revision"]);
    assert_eq!(report["summary"]["processors"], 1);
    let record = &report["records"][0];
    assert_eq!(record["outcome"]["outcome"], "captured");
    let digest = record["outcome"]["blob_digest"].as_str().unwrap();
    let hex = digest.strip_prefix("sha256:").unwrap();
    let blob = std::fs::read(bundle.join("plugin-state/blobs").join(hex)).unwrap();
    assert_eq!(blob, expected);
    assert_eq!(format!("{:x}", Sha256::digest(&blob)), hex);
}

fn assert_unavailable_graph(app: &SynvelisApp) -> RoutingActivationState {
    let engine = app.routing_engine.as_ref().unwrap();
    let receipt = engine.receipt().unwrap();
    assert!(
        matches!(
            receipt.state,
            RoutingActivationState::Blocked {
                fault: synvelis_project::RoutingFault::PluginUnavailable,
                last_good_generation: None
            } | RoutingActivationState::Failed {
                fault: synvelis_project::RoutingFault::PluginUnavailable,
                last_good_generation: None
            }
        ),
        "expected an honest graph refusal: {receipt:?}"
    );
    assert_eq!(receipt.published_generation, None);
    // The boot receipt carries the raw runtime generation zero; the
    // control surface treats it as never observed, not an active plan.
    assert_eq!(receipt.observed_active_generation, Some(0));
    assert_eq!(engine.control_generation(), None);
    assert_eq!(engine.plugin_state_handles(0).len(), 0);
    receipt.state
}

// An unselected external ABI still uses the unchanged L0 route. These
// exact RF adapters deliberately do not furnish a Send L0 endpoint; the
// old product graph refused it too. Separately prove actual L0 direct
// host DSP and provenance, never call direct PCM a product graph pass.
fn assert_l0_direct(host: &mut ruviform_plugin_host::PluginHost, fixture: &Fixture) {
    use ruviform_audio_core::{PlanarBufferView, PlanarBufferViewMut, SampleRate};
    use ruviform_plugin_core::{EventList, HostInput, HostOutput, ProcessConfig, ProcessResult};
    use ruviform_plugin_host::{EndpointBounds, HostError};
    let HostReply::Instantiated { handle } = host
        .execute(HostCommand::Instantiate {
            plugin_id: fixture.selected.descriptor.id.to_owned(),
        })
        .unwrap()
    else {
        panic!("actual default L0 instance");
    };
    host.execute(HostCommand::Initialize { handle }).unwrap();
    assert_provenance(
        host,
        handle,
        &fixture.selected,
        &fixture.digest,
        PluginHostMode::InProcess,
    );
    host.execute(HostCommand::Activate {
        handle,
        config: ProcessConfig::new(SampleRate::new(48_000).unwrap(), 1, 256).unwrap(),
    })
    .unwrap();
    host.execute(HostCommand::StartProcessing { handle })
        .unwrap();
    assert_eq!(
        host.prepare_endpoint(
            handle,
            EndpointBounds {
                max_frames: 256,
                channels: 2
            }
        )
        .err(),
        Some(HostError::EndpointUnavailable)
    );
    let left = [0.25_f32; BLOCK];
    let right = [-0.5_f32; BLOCK];
    let input = [&left[..], &right[..]];
    let input_view = PlanarBufferView::new(&input).unwrap();
    let inputs = [HostInput(&input_view)];
    let mut out_left = [0.0_f32; BLOCK];
    let mut out_right = [0.0_f32; BLOCK];
    let mut output = [&mut out_left[..], &mut out_right[..]];
    let mut output_view = PlanarBufferViewMut::new(&mut output).unwrap();
    let mut outputs = [HostOutput(&mut output_view)];
    assert_eq!(
        host.process(handle, &inputs, &mut outputs, EventList::empty(256), None),
        Ok(ProcessResult::CONTINUE)
    );
    assert_eq!(out_left.map(f32::to_bits), left.map(f32::to_bits));
    assert_eq!(out_right.map(f32::to_bits), right.map(f32::to_bits));
    host.execute(HostCommand::StopProcessing { handle })
        .unwrap();
    host.execute(HostCommand::Deactivate { handle }).unwrap();
    host.execute(HostCommand::Destroy { handle }).unwrap();
}

fn default_l0(fixture: &Fixture, legacy: bool) -> RoutingActivationState {
    let root = Scratch::new("default-l0");
    let bundle = root.0.join("bundle");
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1869".to_owned()));
    app.project_new(bundle.to_str().unwrap(), None).unwrap();
    let _ = add_audio_processor(&mut app, &root.0, &fixture.selected);
    let original = app.workspace().session().project().clone();
    let policy = if legacy {
        // This is the old native composition policy verbatim.
        let artifact = fixture.artifact.clone();
        ProductRoutingReattachPolicy::new(move || {
            let registry = ExplicitPluginRegistry::load([artifact.clone()])
                .map_err(|error| ProductPluginRegistryRebuildError::new(error.to_string()))?;
            Ok(ProductPluginComposition::in_process(
                registry.into_product_plugins(),
            ))
        })
    } else {
        fixture.policy(ProductL1Routes::default())
    };
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
    assert_eq!(app.workspace().session().project(), &original);
    let state = assert_unavailable_graph(&app);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    assert_l0_direct(&mut host.borrow_mut(), fixture);
    state
}

fn positive(fixture: &Fixture) {
    let root = Scratch::new(fixture.artifact.format.as_str());
    let bundle = root.0.join("bundle");
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1869".to_owned()));
    app.project_new(bundle.to_str().unwrap(), None).unwrap();
    let processor = add_audio_processor(&mut app, &root.0, &fixture.selected);
    let original = app.workspace().session().project().clone();
    compose_product_routing_with_policy(
        &mut app,
        Some(bundle.clone()),
        fixture.policy(fixture.config()),
    )
    .unwrap();
    assert_eq!(app.workspace().session().project(), &original);
    let (generation, handle) = drive_pcm(&app, processor, LOOKAHEAD);
    let capture = app.plugin_state_capture.as_ref().unwrap();
    let host = capture.preset_host();
    assert!(app.composition_plugin_editor_host_installed());
    let mut host_ref = host.borrow_mut();
    assert_provenance(
        &mut host_ref,
        handle,
        &fixture.selected,
        &fixture.digest,
        PluginHostMode::OutOfProcess,
    );
    // Unselected sibling from the very same explicitly registered module
    // must still instantiate as L0 on the actual composition-owned host.
    let HostReply::Instantiated { handle: sibling } = host_ref
        .execute(HostCommand::Instantiate {
            plugin_id: fixture.sibling.descriptor.id.to_owned(),
        })
        .unwrap()
    else {
        panic!("unselected sibling");
    };
    host_ref
        .execute(HostCommand::Initialize { handle: sibling })
        .unwrap();
    assert_provenance(
        &mut host_ref,
        sibling,
        &fixture.sibling,
        &fixture.digest,
        PluginHostMode::InProcess,
    );
    host_ref
        .execute(HostCommand::Destroy { handle: sibling })
        .unwrap();
    let expected = state_bytes(fixture.artifact.format);
    let HostReply::State { bytes } = host_ref.execute(HostCommand::SaveState { handle }).unwrap()
    else {
        panic!("selected instance state");
    };
    assert_eq!(bytes, expected);
    drop(host_ref);
    assert_state_on_save(&mut app, &bundle, generation, &expected);
    let current = app
        .routing_engine
        .as_ref()
        .unwrap()
        .plugin_state_handles(generation);
    assert_eq!(current[0].handle, handle);
    assert_eq!(app.workspace().session().project(), &original);
}

fn refusals(fixture: &Fixture) {
    let id = fixture.selected.descriptor.id.to_owned();
    let scratch = Scratch::new("reject");
    let other = match fixture.artifact.format {
        PluginArtifactFormat::Vst3 => "clap",
        PluginArtifactFormat::Clap => "vst3",
    };
    for (key, value, expected) in [
        (
            "descriptor",
            json!("unregistered-1869"),
            ProductL1RouteError::UnregisteredDescriptor("unregistered-1869".into()),
        ),
        (
            "format",
            json!(other),
            ProductL1RouteError::FormatMismatch(id.clone()),
        ),
        (
            "artifact_sha256",
            json!("0".repeat(64)),
            ProductL1RouteError::ArtifactMismatch(id.clone()),
        ),
        (
            "runner",
            json!(scratch.0.join("missing-runner")),
            ProductL1RouteError::RunnerUnavailable(id.clone()),
        ),
        (
            "runner_sha256",
            json!("0".repeat(64)),
            ProductL1RouteError::RunnerMismatch(id.clone()),
        ),
        (
            "runner",
            json!(fixture.artifact.path),
            ProductL1RouteError::RunnerConflict(id),
        ),
    ] {
        let mut row = fixture.row();
        row[key] = value;
        assert_eq!(
            parse(&row).compose(fixture.registry()).err(),
            Some(expected),
            "{key}"
        );
    }
}

fn reattach_revalidates_runner(fixture: &Fixture) {
    let scratch = Scratch::new("reattach");
    let staged_runner = scratch.0.join(fixture.runner.file_name().unwrap());
    std::fs::copy(&fixture.runner, &staged_runner).unwrap();
    let mut row = fixture.row();
    row["runner"] = json!(staged_runner);
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1869".to_owned()));
    // Provision without a project; no child is launched. Removing this
    // scratch copy simulates an unavailable trusted installation at rebuild.
    compose_product_routing_with_policy(&mut app, None, fixture.policy(parse(&row))).unwrap();
    std::fs::remove_file(staged_runner).unwrap();
    let bundle = scratch.0.join("bundle");
    let info = app.project_new(bundle.to_str().unwrap(), None).unwrap();
    let receipt = &info["engine_reattach"];
    assert_eq!(receipt["outcome"], "not_attached");
    assert_eq!(receipt["registry_rebuild"], "failed");
    assert_eq!(receipt["failure_reason"], "registry_rebuild_failed");
    assert!(app.routing_engine.is_none());
    assert!(!app.composition_plugin_editor_host_installed());
}

// A trusted executable digest is not an ABI claim. Point the selected
// route at the other controlled production runner with its real expected
// digest. Only the child Hello/Scan/load handshake can qualify the route.
fn wrong_abi_does_not_fallback(fixture: &Fixture) {
    let other = match fixture.artifact.format {
        PluginArtifactFormat::Vst3 => "CLAP",
        PluginArtifactFormat::Clap => "VST3",
    };
    let (runner, digest) = pinned_file(&format!("SYNVELIS_L1_PROVISION_{other}_RUNNER"));
    let mut row = fixture.row();
    row["runner"] = json!(runner);
    row["runner_sha256"] = json!(digest);
    let root = Scratch::new("wrong-abi");
    let bundle = root.0.join("bundle");
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1869".to_owned()));
    app.project_new(bundle.to_str().unwrap(), None).unwrap();
    let _ = add_audio_processor(&mut app, &root.0, &fixture.selected);
    let original = app.workspace().session().project().clone();
    compose_product_routing_with_policy(&mut app, Some(bundle), fixture.policy(parse(&row)))
        .unwrap();
    let _ = assert_unavailable_graph(&app);
    assert_eq!(app.workspace().session().project(), &original);
}

fn verify_format(format: PluginArtifactFormat) {
    let fixture = Fixture::new(format);
    refusals(&fixture);
    reattach_revalidates_runner(&fixture);
    wrong_abi_does_not_fallback(&fixture);
    assert_eq!(default_l0(&fixture, true), default_l0(&fixture, false));
    positive(&fixture);
}

#[test]
#[ignore = "requires independently pinned exact-lock VST3 artifact and production generic runner"]
fn real_vst3_explicit_production_route_keeps_other_l0_and_actual_pcm_state() {
    verify_format(PluginArtifactFormat::Vst3);
}

#[test]
#[ignore = "requires independently pinned exact-lock CLAP artifact and production generic runner"]
fn real_clap_explicit_production_route_keeps_other_l0_and_actual_pcm_state() {
    verify_format(PluginArtifactFormat::Clap);
}
