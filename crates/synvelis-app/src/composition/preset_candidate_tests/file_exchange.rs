//! Actual selected VST3 disk exchange via Linux held directory publication.
//! The source fixture is unmodified current-lock RF; this is not GUI proof.
use super::*;
use crate::vstpreset::{Vst3PresetExportError, Vst3PresetExportReceipt};
use ruviform_io_file::{
    DurabilityEvidence, PublishEffect, PublishFailureKind, PublishParent, PublishPhase, TempState,
};
use ruviform_plugin_vst3::preset::{PresetError, decode_v1};
use std::{
    error::Error, ffi::OsStr, fs::File, io::ErrorKind, os::unix::fs::MetadataExt, path::Path,
};

// Independent small canonical fixture bytes. The RFST payload oracle is
// the same known test fixture law used by the existing real Apply tests;
// the file framing is checked independently of the decoder/encoder.
fn expected_file(class: PresetClassId, layout: PresetLayout) -> Vec<u8> {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let component = rfst(1.0);
    let controller = match layout {
        PresetLayout::Single => Vec::new(),
        PresetLayout::Distributed => rfst(0.5),
        _ => unreachable!(),
    };
    assert_eq!(component.len(), 20);
    let cont = !controller.is_empty();
    let directory = 48 + component.len() + controller.len();
    let mut bytes = b"VST3".to_vec();
    bytes.extend_from_slice(&1_i32.to_le_bytes());
    for byte in class.0 {
        bytes.push(HEX[usize::from(byte / 16)]);
        bytes.push(HEX[usize::from(byte % 16)]);
    }
    bytes.extend_from_slice(&i64::try_from(directory).unwrap().to_le_bytes());
    bytes.extend_from_slice(&component);
    bytes.extend_from_slice(&controller);
    assert_eq!(bytes.len(), directory);
    bytes.extend_from_slice(b"List");
    bytes.extend_from_slice(&(if cont { 2_i32 } else { 1_i32 }).to_le_bytes());
    bytes.extend_from_slice(b"Comp");
    bytes.extend_from_slice(&48_i64.to_le_bytes());
    bytes.extend_from_slice(&20_i64.to_le_bytes());
    if cont {
        bytes.extend_from_slice(b"Cont");
        bytes.extend_from_slice(&68_i64.to_le_bytes());
        bytes.extend_from_slice(&20_i64.to_le_bytes());
    }
    assert_eq!(bytes.len(), if cont { 136 } else { 96 });
    bytes
}

fn assert_single_file(directory: &Path) {
    let entries = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(entries, [std::ffi::OsString::from("selected.vstpreset")]);
}

// Exercise refusal on the still-live Processing owner, then explicitly
// establish the already-supported stable test-owner capture boundary.
fn qualify_donor(
    donor: &FixtureRun,
    layout: PresetLayout,
    class: PresetClassId,
    directory: &Path,
    export: &impl Fn(PresetLayout) -> Result<Vst3PresetExportReceipt, Vst3PresetExportError>,
) -> (Vec<u8>, ProjectRevision, usize) {
    let original = capture_actual(donor);
    assert_eq!(original, preset_blob(layout, 1.0));
    let revision = donor.app.workspace().session().revision();
    let history = donor
        .app
        .workspace()
        .session()
        .history_content_provenance()
        .count();
    // Explicit export has no permission to stop a Processing owner.
    assert!(matches!(
        export(layout),
        Err(Vst3PresetExportError::NotQuiescent)
    ));
    assert_eq!(
        donor
            .composition
            .observer()
            .lifecycle_state(donor.endpoint.handle),
        Some(LifecycleState::Processing)
    );
    assert_original(donor, &original, revision, history);
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 0);

    // The manually pumped owner explicitly establishes the supported,
    // stable Activated test boundary; no more callbacks on this donor.
    donor
        .composition
        .observer()
        .host
        .borrow_mut()
        .execute(HostCommand::StopProcessing {
            handle: donor.endpoint.handle,
        })
        .unwrap();
    assert_eq!(
        donor
            .composition
            .observer()
            .lifecycle_state(donor.endpoint.handle),
        Some(LifecycleState::Activated)
    );
    assert_original(donor, &original, revision, history);
    if layout == PresetLayout::Distributed {
        assert!(matches!(
            export(PresetLayout::Single),
            Err(Vst3PresetExportError::Encode(PresetError::LayoutMismatch))
        ));
        assert_eq!(std::fs::read_dir(directory).unwrap().count(), 0);
    } else {
        // The Single layout cannot import a real nonempty Cont chunk.
        // An empty Cont under Distributed is deliberately lossless and is
        // not an error in the current SDK contract.
        let incompatible = expected_file(class, PresetLayout::Distributed);
        assert!(matches!(
            donor.app.inspect_selected_vst3_preset(
                donor.selected,
                &donor.entry,
                layout,
                incompatible.as_slice()
            ),
            Err(Vst3PresetPreviewError::Decode(PresetError::LayoutMismatch))
        ));
    }
    (original, revision, history)
}

// RF's held anonymous link adapter deliberately preserves uncertainty
// even on real EEXIST; actual readback/identity in this isolated fixture
// must not be used to relabel that general SDK receipt as NotPublished.
fn require_existing_leaf_refusal(
    export: &impl Fn(PresetLayout) -> Result<Vst3PresetExportReceipt, Vst3PresetExportError>,
    layout: PresetLayout,
    path: &Path,
    bytes: &[u8],
) {
    let old_metadata = std::fs::metadata(path).unwrap();
    let error = export(layout).expect_err("CreateNew cannot overwrite the live file");
    let Vst3PresetExportError::Publish(mut failure) = error else {
        panic!("expected held publication failure, got {error:?}");
    };
    assert_eq!(failure.kind(), PublishFailureKind::Io);
    assert_eq!(failure.phase(), PublishPhase::Publish);
    assert_eq!(failure.effect(), PublishEffect::Indeterminate);
    let cause = failure
        .source()
        .unwrap()
        .downcast_ref::<std::io::Error>()
        .unwrap();
    assert_eq!(cause.kind(), ErrorKind::AlreadyExists);
    let recovery = failure
        .take_recovery_handle()
        .expect("owned anonymous stage");
    assert!(recovery.info().temp_path().is_none());
    assert_eq!(
        recovery.inspect().unwrap().temp_state(),
        TempState::Retained
    );
    assert_eq!(recovery.cleanup().unwrap().temp_state(), TempState::Absent);
    let current_metadata = std::fs::metadata(path).unwrap();
    assert_eq!(
        (old_metadata.dev(), old_metadata.ino(), old_metadata.len()),
        (
            current_metadata.dev(),
            current_metadata.ino(),
            current_metadata.len()
        )
    );
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

fn export_donor(
    donor: &FixtureRun,
    layout: PresetLayout,
    class: PresetClassId,
    directory: &Path,
) -> (PathBuf, Vst3PresetExportReceipt, Vec<u8>, Vst3PresetPreview) {
    std::fs::create_dir(directory).unwrap();
    let parent = PublishParent::open_selected(directory).unwrap();
    let leaf = OsStr::new("selected.vstpreset");
    let path = directory.join(leaf);
    let export = |proposed| {
        donor
            .app
            .export_selected_vst3_preset(donor.selected, &donor.entry, proposed, &parent, leaf)
    };
    let (original, revision, history) = qualify_donor(donor, layout, class, directory, &export);
    let receipt = export(layout).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes, expected_file(class, layout));
    assert_eq!(decode_v1(&bytes, class, layout).unwrap(), original);
    assert_eq!(receipt.instance_id, donor.selected);
    assert_eq!(receipt.base_revision, revision);
    assert_eq!(receipt.captured_state_digest, sha256_hex(&original));
    assert_eq!(receipt.file_digest, sha256_hex(&bytes));
    assert_eq!(receipt.publication.destination(), path.as_path());
    assert_eq!(
        receipt.publication.durability(),
        DurabilityEvidence::FileAndDirectorySynced
    );
    assert_eq!(receipt.publication.temp_state(), TempState::Absent);
    assert!(receipt.publication.recovery_handle().is_none());
    require_existing_leaf_refusal(&export, layout, &path, &bytes);
    assert_single_file(directory);
    assert_original(donor, &original, revision, history);
    assert_eq!(
        donor
            .composition
            .observer()
            .lifecycle_state(donor.endpoint.handle),
        Some(LifecycleState::Activated)
    );
    let preview = donor
        .app
        .inspect_selected_vst3_preset(
            donor.selected,
            &donor.entry,
            layout,
            File::open(&path).unwrap(),
        )
        .unwrap();
    assert_eq!(preview.input_digest, receipt.file_digest);
    assert_eq!(preview.decoded_state_digest, receipt.captured_state_digest);
    (path, receipt, original, preview)
}

fn different_gain_receiver(
    root: &Path,
    name: &str,
    layout: PresetLayout,
    class: PresetClassId,
) -> (
    SynvelisApp,
    ProcessorId,
    PluginInstanceId,
    PluginRegistryEntry,
) {
    let (entry, policy) = registered_policy(name);
    std::fs::create_dir(root).unwrap();
    let bundle = root.join("project");
    let mut app = SynvelisApp::new(BackendReport::available(
        "test",
        "actual-file-receiver".into(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some("actual file receiver"))
        .unwrap();
    let (processor, selected) = add_pcm_track(&mut app, root, &entry);
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
    drive_new_generation_pcm(&app, processor, 1.0);
    // An actual ordinary App Apply establishes an independent non-default
    // receiver; no direct host-side mutation of the incumbent owner.
    stop_at_origin(&app);
    let setup = encode_v1(&preset_blob(layout, 0.5), class, layout).unwrap();
    let setup_preview = app
        .inspect_selected_vst3_preset(selected, &entry, layout, setup.as_slice())
        .unwrap();
    let receipt = app
        .apply_selected_vst3_preset(selected, &entry, &setup_preview, setup.as_slice())
        .unwrap();
    assert_eq!(
        receipt.adopted_digest,
        ContentDigest::sha256(&preset_blob(layout, 0.5))
    );
    drive_new_generation_pcm(&app, processor, 0.5);
    stop_at_origin(&app);
    (app, processor, selected, entry)
}

fn run_file_exchange(name: &str, layout: PresetLayout) {
    let donor = fixture_run(name);
    let class = PresetClassId::from_native_descriptor_id(donor.entry.descriptor.id).unwrap();
    let directory = donor.root.path().join("file-exchange");
    let (path, receipt, original, donor_preview) = export_donor(&donor, layout, class, &directory);
    let donor_revision = donor.app.workspace().session().revision();
    let donor_history = donor
        .app
        .workspace()
        .session()
        .history_content_provenance()
        .count();
    let (mut receiver, processor, selected, entry) =
        different_gain_receiver(&donor.root.path().join("receiver"), name, layout, class);
    assert_eq!(entry.artifact_identity, donor.entry.artifact_identity);
    assert_eq!(entry.descriptor.id, donor.entry.descriptor.id);
    let (generation, previous) = active_preset_endpoint(&receiver, processor);
    let project = receiver.workspace().session().project().clone();
    let revision = receiver.workspace().session().revision();
    let history = receiver
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let preview = receiver
        .inspect_selected_vst3_preset(selected, &entry, layout, File::open(&path).unwrap())
        .unwrap();
    assert_eq!(preview.instance_id, selected);
    assert_eq!(preview.base_revision, revision);
    assert_eq!(preview.input_digest, receipt.file_digest);
    assert_eq!(preview.decoded_state_digest, receipt.captured_state_digest);
    assert_eq!(preview.artifact_digest, donor_preview.artifact_digest);
    assert_eq!(preview.component_class_id, class);
    assert_ne!(
        preview.binding.host_runtime_instance,
        donor_preview.binding.host_runtime_instance
    );
    // The file is transferable; the previous owner's intent is not.
    assert!(
        receiver
            .apply_selected_vst3_preset(
                selected,
                &entry,
                &donor_preview,
                File::open(&path).unwrap()
            )
            .is_err()
    );
    assert_eq!(receiver.workspace().session().project(), &project);
    assert_eq!(receiver.workspace().session().revision(), revision);
    assert_eq!(
        receiver
            .workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history
    );
    assert_eq!(active_preset_endpoint(&receiver, processor).0, generation);
    assert_eq!(
        active_preset_endpoint(&receiver, processor).1.handle,
        previous.handle
    );
    let applied = receiver
        .apply_selected_vst3_preset(selected, &entry, &preview, File::open(&path).unwrap())
        .unwrap();
    assert_eq!(
        applied.previous_digest,
        ContentDigest::sha256(&preset_blob(layout, 0.5))
    );
    assert_eq!(applied.adopted_digest, ContentDigest::sha256(&original));
    assert_eq!(applied.revision, ProjectRevision(revision.0 + 1));
    assert_eq!(
        receiver
            .workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history + 1
    );
    assert_eq!(
        saved_ref_digest(&receiver, processor),
        applied.adopted_digest
    );
    assert_ne!(
        drive_new_generation_pcm(&receiver, processor, 1.0),
        previous.handle
    );
    assert_eq!(std::fs::read(&path).unwrap(), expected_file(class, layout));
    assert_single_file(&directory);
    assert_original(&donor, &original, donor_revision, donor_history);
}

#[test]
#[ignore = "requires same-lock actual VST3 Single runner/artifact and Linux held CreateNew"]
fn real_selected_vst3_file_exchange_single() {
    run_file_exchange("test_stateful_single", PresetLayout::Single);
}

#[test]
#[ignore = "requires same-lock actual VST3 Distributed runner/artifact and Linux held CreateNew"]
fn real_selected_vst3_file_exchange_distributed() {
    run_file_exchange("test_stateful", PresetLayout::Distributed);
}

#[path = "file_exchange/processing.rs"]
mod processing;
