//! Opt-in VST3 state/tail receipt through the pinned RF generic L1 runner.
//! The verifier supplies source-built first-party binaries and separate SHA receipts.

#![cfg(target_os = "linux")]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use ruviform_audio_core::{
    AudioFormat, ChannelLayout, PlanarBufferView, PlanarBufferViewMut, SampleFormat, SampleRate,
};
use ruviform_audio_plugin_bridge::{OfflineHostMode, OfflinePluginAbi, OfflinePluginArtifact};
use ruviform_plugin_core::{
    AdapterIdentity, ArtifactSha256, EventList, HostInput, HostOutput, L1ArtifactLaunch,
    PluginDescriptor, ProcessConfig, sha256_hex, wire,
};
use ruviform_plugin_host::{
    EndpointAttachOptions, EndpointBounds, HostCommand, HostReply, L1ArtifactLauncher,
    OutOfProcessIsolation, PluginEndpoint, PluginHost, ProcessOutcomeProvenance,
};
use synvelis_project::{ContentDigest, PluginRef, ProcessorId, RuntimeInstanceId};
use synvelis_render::plugin_tail::{
    FinitePluginTail, L1PluginTailError, L1PluginTailProof, PluginTailBinding, PluginTailError,
};

const AGE: Duration = Duration::from_secs(10);
const FRAMES: usize = 512;
const FRAMES_U32: u32 = 512;
const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    // RF stateful class UID in Linux byte order.
    id: "8d2f6b94a1c53e07f4b89d26c7e35a81",
    name: "test_stateful",
    vendor: "Ruviform Test",
    version: "0.0.0",
    features: &["Fx"],
};

fn build_receipt(variable: &str, basename: &str) -> (PathBuf, ArtifactSha256) {
    let path = PathBuf::from(env::var_os(variable).expect(variable))
        .canonicalize()
        .unwrap();
    assert_eq!(
        path.file_name().and_then(std::ffi::OsStr::to_str),
        Some(basename)
    );
    let receipt_var = format!("{variable}_SHA256");
    let digest = ArtifactSha256::new(env::var(&receipt_var).expect(&receipt_var)).unwrap();
    assert_eq!(sha256_hex(&fs::read(&path).unwrap()), digest.as_str());
    (path, digest)
}

fn activated_fixture() -> (PluginHost, PluginTailBinding, Vec<u8>) {
    assert_eq!(wire::WIRE_VERSION, 20);
    let (runner, _) = build_receipt("SV1048_VST3_RUNNER", "ruviform-plugin-vst3-artifact-runner");
    let (artifact, sha) = build_receipt("SV1048_VST3_ARTIFACT", "libruviform_plugin_test_vst3.so");
    let launch =
        L1ArtifactLaunch::new(artifact, sha.clone(), AdapterIdentity::new("vst3").unwrap());
    let launcher = L1ArtifactLauncher::new(DESCRIPTOR, runner.into_os_string(), launch);
    let mut spec = launcher.out_of_process_spec();
    spec.isolation = OutOfProcessIsolation::Dedicated;
    let mut host = PluginHost::new();
    host.register_out_of_process(spec).unwrap();
    let (binding, bytes) = activate_fixture(&mut host, sha.as_str());
    (host, binding, bytes)
}

fn activate_fixture(host: &mut PluginHost, artifact_sha: &str) -> (PluginTailBinding, Vec<u8>) {
    let HostReply::Instantiated { handle } = host
        .execute(HostCommand::Instantiate {
            plugin_id: DESCRIPTOR.id.to_owned(),
        })
        .unwrap()
    else {
        panic!("expected the live VST3 instance");
    };
    let sample_rate = SampleRate::new(48_000).unwrap();
    host.execute(HostCommand::Initialize { handle }).unwrap();
    host.execute(HostCommand::Activate {
        handle,
        config: ProcessConfig::new(sample_rate, 1, FRAMES_U32).unwrap(),
    })
    .unwrap();
    let HostReply::State { bytes } = host.execute(HostCommand::SaveState { handle }).unwrap()
    else {
        panic!("expected the actual initial state");
    };
    assert!(
        bytes.len() > 4,
        "must not use a synthetic empty state digest"
    );
    let binding = PluginTailBinding {
        runtime: RuntimeInstanceId(1),
        processor: ProcessorId::new(1),
        binding_generation: 1,
        handle,
        plugin: PluginRef {
            descriptor: DESCRIPTOR.id.into(),
            version: DESCRIPTOR.version.into(),
            capability_revision: 1,
        },
        artifact: OfflinePluginArtifact::BinarySha256(artifact_sha.into()),
        abi: OfflinePluginAbi::Vst3,
        host_mode: OfflineHostMode::L1,
        state_digest: ContentDigest::sha256(&bytes),
        format: AudioFormat {
            sample_rate,
            layout: ChannelLayout::Stereo,
            sample_format: SampleFormat::F32,
        },
    };
    (binding, bytes)
}

fn require_real_vst3_block(endpoint: &mut PluginEndpoint) {
    let end = Instant::now() + Duration::from_secs(4);
    let input = [&[0.25_f32; FRAMES][..], &[-0.25_f32; FRAMES][..]];
    let view = PlanarBufferView::new(&input[..]).unwrap();
    let inputs = [HostInput(&view)];
    let (mut left, mut right) = ([0.0_f32; FRAMES], [0.0_f32; FRAMES]);
    loop {
        let mut channels = [&mut left[..], &mut right[..]];
        let mut view = PlanarBufferViewMut::new(&mut channels[..]).unwrap();
        let mut outputs = [HostOutput(&mut view)];
        let outcome = endpoint
            .process_with_provenance(&inputs, &mut outputs, EventList::empty(FRAMES_U32), None)
            .unwrap();
        if outcome.provenance == ProcessOutcomeProvenance::Observed {
            // The source-built fixture starts at unit gain. Check the
            // nonzero stereo block itself, not just publication metadata.
            for (plane, expected) in [(&left, 0.25_f32), (&right, -0.25_f32)] {
                assert!(
                    plane
                        .iter()
                        .all(|sample| sample.to_bits() == expected.to_bits())
                );
            }
            return;
        }
        assert!(Instant::now() < end, "no observed VST3 block");
        thread::sleep(Duration::from_millis(5));
    }
}

fn run_one_block_and_stop(
    host: &mut PluginHost,
    proof: &L1PluginTailProof,
    binding: &PluginTailBinding,
) {
    let handle = binding.handle;
    host.execute(HostCommand::StartProcessing { handle })
        .unwrap();
    assert_eq!(
        proof.require_finite(host, binding, AGE),
        Err(L1PluginTailError::NotQuiescent)
    );
    let mut endpoint = host
        .prepare_endpoint_with_options(
            handle,
            EndpointBounds {
                max_frames: FRAMES_U32,
                channels: 2,
            },
            EndpointAttachOptions::frame_indexed_pcm_v1(),
        )
        .unwrap();
    require_real_vst3_block(&mut endpoint);
    drop(endpoint);
    host.execute(HostCommand::StopProcessing { handle })
        .unwrap();
}

#[test]
#[ignore = "requires same-pin RF VST3 generic runner and test_stateful binary SHA receipts"]
fn stateful_vst3_revalidates_zero_only_for_the_same_live_unchanged_binding() {
    let (mut host, binding, state) = activated_fixture();
    let handle = binding.handle;
    let mut wrong_state = binding.clone();
    wrong_state.state_digest = ContentDigest::sha256(b"not the active state");
    assert!(matches!(
        L1PluginTailProof::observe(&mut host, wrong_state),
        Err(L1PluginTailError::StateMismatch)
    ));
    let proof = L1PluginTailProof::observe(&mut host, binding.clone()).unwrap();
    let mut foreign = binding.clone();
    foreign.runtime = RuntimeInstanceId(2);
    assert_eq!(
        proof.require_finite(&mut host, &foreign, AGE),
        Err(L1PluginTailError::Tail(PluginTailError::BindingChanged))
    );
    assert_eq!(
        proof.require_finite(&mut host, &binding, Duration::ZERO),
        Err(L1PluginTailError::Tail(PluginTailError::Expired))
    );

    run_one_block_and_stop(&mut host, &proof, &binding);
    assert_eq!(
        proof.require_finite(&mut host, &binding, AGE).unwrap(),
        FinitePluginTail::empty_at(binding.format.sample_rate),
    );

    host.execute(HostCommand::RestoreState {
        handle,
        bytes: state,
    })
    .unwrap();
    // Same bytes, same numeric declaration, but a different evidence revision.
    for _ in 0..2 {
        assert_eq!(
            proof.require_finite(&mut host, &binding, AGE),
            Err(L1PluginTailError::Tail(PluginTailError::DeclarationStale))
        );
    }
    host.execute(HostCommand::Deactivate { handle }).unwrap();
    host.execute(HostCommand::Destroy { handle }).unwrap();
    assert_eq!(
        proof.require_finite(&mut host, &binding, AGE),
        Err(L1PluginTailError::NotQuiescent)
    );
}

#[test]
#[ignore = "requires same-pin RF VST3 generic runner and test_stateful binary SHA receipts"]
fn equal_numeric_bindings_in_different_hosts_do_not_share_evidence() {
    let (mut first, binding, _) = activated_fixture();
    let (mut second, collision, _) = activated_fixture();
    // Both handles are the first slot of fresh hosts with the same declared
    // product identity, binary, state digest and negotiated geometry.
    assert_eq!(binding, collision);
    let proof = L1PluginTailProof::observe(&mut first, binding.clone()).unwrap();

    assert_eq!(
        proof.require_finite(&mut second, &collision, AGE),
        Err(L1PluginTailError::BindingMismatch)
    );
    assert_eq!(
        proof.require_finite(&mut first, &binding, AGE).unwrap(),
        FinitePluginTail::empty_at(binding.format.sample_rate),
    );
    for host in [&mut first, &mut second] {
        let handle = binding.handle;
        host.execute(HostCommand::Deactivate { handle }).unwrap();
        host.execute(HostCommand::Destroy { handle }).unwrap();
    }
}

#[test]
#[ignore = "requires same-pin RF VST3 generic runner and test_stateful binary SHA receipts"]
fn reused_slot_after_vst3_reconnect_rejects_the_retired_tail_proof() {
    let (mut host, old, old_state) = activated_fixture();
    let retired_proof = L1PluginTailProof::observe(&mut host, old.clone()).unwrap();
    assert_eq!(
        retired_proof.require_finite(&mut host, &old, AGE).unwrap(),
        FinitePluginTail::empty_at(old.format.sample_rate)
    );
    run_one_block_and_stop(&mut host, &retired_proof, &old);
    host.execute(HostCommand::Deactivate { handle: old.handle })
        .unwrap();
    host.execute(HostCommand::Destroy { handle: old.handle })
        .unwrap();

    let OfflinePluginArtifact::BinarySha256(artifact) = &old.artifact else {
        panic!("real binary only");
    };
    let (replacement, new_state) = activate_fixture(&mut host, artifact);
    assert_eq!(replacement.handle.slot(), old.handle.slot());
    assert_ne!(replacement.handle.generation(), old.handle.generation());
    assert_eq!(new_state, old_state);
    // Deliberately retain the external product's numeric generation and
    // every other visible binding fact. Only the real registry lease
    // distinguishes the replacement.
    let mut expected = old.clone();
    expected.handle = replacement.handle;
    assert_eq!(replacement, expected);
    assert_eq!(
        retired_proof.require_finite(&mut host, &old, AGE),
        Err(L1PluginTailError::NotQuiescent)
    );
    assert_eq!(
        retired_proof.require_finite(&mut host, &replacement, AGE),
        Err(L1PluginTailError::Tail(PluginTailError::BindingChanged))
    );

    let fresh = L1PluginTailProof::observe(&mut host, replacement.clone()).unwrap();
    run_one_block_and_stop(&mut host, &fresh, &replacement);
    assert_eq!(
        fresh.require_finite(&mut host, &replacement, AGE).unwrap(),
        FinitePluginTail::empty_at(replacement.format.sample_rate)
    );
    host.execute(HostCommand::Deactivate {
        handle: replacement.handle,
    })
    .unwrap();
    host.execute(HostCommand::Destroy {
        handle: replacement.handle,
    })
    .unwrap();
}
