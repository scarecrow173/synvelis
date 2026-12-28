//! Actual normal manual Stop retains the selected VST3 Processing owner.
//! Capture+held publication must not stop or replace it to fabricate stability.

use super::*;
use std::time::Duration;
use synvelis_player::driver::DriverState;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Donor {
    app: SynvelisApp,
    processor: ProcessorId,
    selected: PluginInstanceId,
    entry: PluginRegistryEntry,
    generation: u64,
    endpoint: PluginStateEndpoint,
    original: synvelis_project::Project,
    revision: ProjectRevision,
    history: usize,
}

impl Donor {
    fn new(root: &Path, name: &str) -> Self {
        let (entry, policy) = registered_policy(name);
        std::fs::create_dir(root).unwrap();
        let bundle = root.join("project");
        let mut app = SynvelisApp::new(BackendReport::available(
            "test",
            "stopped file donor".into(),
        ));
        app.project_new(bundle.to_str().unwrap(), Some("stopped file donor"))
            .unwrap();
        let (processor, selected) = add_pcm_track(&mut app, root, &entry);
        compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
        let handle = drive_new_generation_pcm(&app, processor, 1.0);
        let (generation, endpoint) = active_preset_endpoint(&app, processor);
        assert_eq!(handle, endpoint.handle);
        let original = app.workspace().session().project().clone();
        let revision = app.workspace().session().revision();
        let history = app
            .workspace()
            .session()
            .controller()
            .history_states()
            .count();
        Self {
            app,
            processor,
            selected,
            entry,
            generation,
            endpoint,
            original,
            revision,
            history,
        }
    }

    fn export(
        &self,
        layout: PresetLayout,
        parent: &PublishParent,
        leaf: &OsStr,
    ) -> Result<Vst3PresetExportReceipt, Vst3PresetExportError> {
        self.app
            .export_selected_vst3_preset(self.selected, &self.entry, layout, parent, leaf)
    }

    fn owner_unchanged(&self, expected: &[u8], stopped: bool) {
        let session = self.app.workspace().session();
        assert_eq!(session.project(), &self.original);
        assert_eq!(session.revision(), self.revision);
        assert_eq!(session.controller().history_states().count(), self.history);
        let (generation, endpoint) = active_preset_endpoint(&self.app, self.processor);
        assert_eq!(generation, self.generation);
        assert_eq!(endpoint.handle, self.endpoint.handle);
        let host = self
            .app
            .plugin_state_capture
            .as_ref()
            .unwrap()
            .preset_host();
        assert_eq!(
            host.borrow().lifecycle_state(endpoint.handle),
            Some(LifecycleState::Processing)
        );
        // seek(0) can enqueue a final block.
        settle_before_readback(&host.borrow(), endpoint.handle);
        let HostReply::State { bytes } = host
            .borrow_mut()
            .execute(HostCommand::SaveState {
                handle: endpoint.handle,
            })
            .unwrap()
        else {
            panic!("actual selected Processing owner state")
        };
        assert_eq!(bytes, expected);
        assert_eq!(
            host.borrow().lifecycle_state(endpoint.handle),
            Some(LifecycleState::Processing)
        );
        let engine = self.app.routing_engine.as_ref().unwrap();
        engine.with_probe_bridge(|bridge| {
            if stopped {
                assert_eq!(bridge.engine().state(), DriverState::Stopped);
                assert_eq!(bridge.engine().cursor(), 0);
            } else {
                assert_eq!(bridge.engine().state(), DriverState::Playing);
            }
        });
    }

    fn drain_at_stop(&mut self) {
        // Same production notice/report drains as ordinary ui_pump.
        // Never consume or manufacture the host's watermark in the test.
        self.app.drain_control_param_notices();
        self.app.drain_control_reports();
        let session = self.app.workspace().session();
        let (owner, evidence) = self
            .app
            .routing_engine
            .as_ref()
            .unwrap()
            .quiescent_preset_capture_evidence(
                session.project(),
                session.revision(),
                &session.controller().baseline_identity(),
                self.generation,
                self.processor,
                self.endpoint.handle,
            )
            .expect("actual observed stopped owner is capture eligible");
        assert_eq!(owner.cursor, 0);
        assert!(evidence.physical_calls > 0);
        assert_eq!(
            evidence.observed_calls + evidence.latency_warmup_calls,
            evidence.physical_calls
        );
    }
}

fn require_nonorigin_stop_refusal(
    donor: &Donor,
    layout: PresetLayout,
    parent: &PublishParent,
    leaf: &OsStr,
) {
    let engine = donor.app.routing_engine.as_ref().unwrap();
    let cursor = engine.with_probe_bridge(|bridge| {
        bridge.engine_mut().stop();
        assert_eq!(bridge.engine().state(), DriverState::Stopped);
        bridge.engine().cursor()
    });
    assert!(cursor > 0);
    assert!(matches!(
        donor.export(layout, parent, leaf),
        Err(Vst3PresetExportError::NotQuiescent)
    ));
    engine.with_probe_bridge(|bridge| {
        assert_eq!(bridge.engine().state(), DriverState::Stopped);
        assert_eq!(bridge.engine().cursor(), cursor);
    });
}

fn stopped_export(
    donor: &mut Donor,
    layout: PresetLayout,
    class: PresetClassId,
    directory: &Path,
) -> (PathBuf, Vst3PresetExportReceipt, Vst3PresetPreview) {
    std::fs::create_dir(directory).unwrap();
    let parent = PublishParent::open_selected(directory).unwrap();
    let leaf = OsStr::new("selected.vstpreset");
    let path = directory.join(leaf);
    let original = preset_blob(layout, 1.0);
    // An actual playing manual owner is refused, and export cannot
    // change its driver cursor/ABI lifecycle to manufacture success.
    assert!(matches!(
        donor.export(layout, &parent, leaf),
        Err(Vst3PresetExportError::NotQuiescent)
    ));
    donor.owner_unchanged(&original, false);
    assert!(!path.exists());
    require_nonorigin_stop_refusal(donor, layout, &parent, leaf);
    assert!(!path.exists());

    stop_at_origin(&donor.app);
    donor.owner_unchanged(&original, true);
    // Even stopped at origin, a missing ordinary outcome drain is not
    // affirmative capture evidence.
    assert!(matches!(
        donor.export(layout, &parent, leaf),
        Err(Vst3PresetExportError::NotQuiescent)
    ));
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 0);
    donor.drain_at_stop();

    let receipt = donor
        .export(layout, &parent, leaf)
        .expect("real stopped Processing owner must export after the ordinary observed boundary");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes, expected_file(class, layout));
    assert_eq!(decode_v1(&bytes, class, layout).unwrap(), original);
    assert_eq!(receipt.instance_id, donor.selected);
    assert_eq!(receipt.base_revision, donor.revision);
    assert_eq!(receipt.captured_state_digest, sha256_hex(&original));
    assert_eq!(receipt.file_digest, sha256_hex(&bytes));
    assert_eq!(receipt.publication.destination(), path.as_path());
    assert_eq!(
        receipt.publication.durability(),
        DurabilityEvidence::FileAndDirectorySynced
    );
    assert_eq!(receipt.publication.temp_state(), TempState::Absent);
    assert!(receipt.publication.recovery_handle().is_none());

    require_existing_leaf_refusal(
        &|proposed| donor.export(proposed, &parent, leaf),
        layout,
        &path,
        &bytes,
    );
    if layout == PresetLayout::Distributed {
        assert!(matches!(
            donor.export(PresetLayout::Single, &parent, OsStr::new("mismatch")),
            Err(Vst3PresetExportError::Encode(PresetError::LayoutMismatch))
        ));
    }
    let mut foreign = donor.entry.clone();
    foreign.artifact_identity = Some(ruviform_plugin_core::PluginArtifactIdentity::BinarySha256(
        "0".repeat(64),
    ));
    assert!(matches!(
        donor.app.export_selected_vst3_preset(
            donor.selected,
            &foreign,
            layout,
            &parent,
            OsStr::new("foreign")
        ),
        Err(Vst3PresetExportError::Selection(
            Vst3PresetPreviewError::SelectionMismatch
        ))
    ));
    assert_single_file(directory);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    donor.owner_unchanged(&original, true);
    let preview = donor
        .app
        .inspect_selected_vst3_preset(
            donor.selected,
            &donor.entry,
            layout,
            File::open(&path).unwrap(),
        )
        .unwrap();
    assert_eq!(preview.decoded_state_digest, receipt.captured_state_digest);
    assert_eq!(preview.input_digest, receipt.file_digest);
    (path, receipt, preview)
}

fn resume(donor: &Donor) -> Vec<Vec<f32>> {
    let engine = donor.app.routing_engine.as_ref().unwrap();
    let mut pcm = vec![Vec::new(), Vec::new()];
    for _ in 0..PRESET_LOOKAHEAD + 4 {
        std::thread::sleep(Duration::from_millis(20));
        let step = engine.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(step.frames, PRESET_BLOCK as u64);
        for (out, channel) in pcm.iter_mut().zip(step.pcm) {
            out.extend(channel);
        }
    }
    // Existing queued physical lookahead may contain pre-seek samples.
    // Compare that prefix to an actual no-export twin. The new origin
    // after lookahead is an independent known audio-source oracle.
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), (PRESET_LOOKAHEAD + 4) * PRESET_BLOCK);
        for (frame, actual) in plane[PRESET_LOOKAHEAD * PRESET_BLOCK..].iter().enumerate() {
            assert_eq!(
                actual.to_bits(),
                synvelis_player::fixture::fixture_sample_f32(channel, frame).to_bits(),
                "resume ch {channel} frame {frame}"
            );
        }
    }
    assert!(pcm.iter().flatten().all(|sample| sample.is_finite()));
    pcm
}

fn apply_file_receiver(
    root: &Path,
    name: &str,
    layout: PresetLayout,
    class: PresetClassId,
    path: &Path,
    receipt: &Vst3PresetExportReceipt,
    donor_preview: &Vst3PresetPreview,
) {
    let (mut receiver, processor, selected, entry) =
        different_gain_receiver(root, name, layout, class);
    let (generation, endpoint) = active_preset_endpoint(&receiver, processor);
    let original = receiver.workspace().session().project().clone();
    let revision = receiver.workspace().session().revision();
    let history = receiver
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let preview = receiver
        .inspect_selected_vst3_preset(selected, &entry, layout, File::open(path).unwrap())
        .unwrap();
    assert_eq!(preview.input_digest, receipt.file_digest);
    assert_eq!(preview.decoded_state_digest, receipt.captured_state_digest);
    assert_ne!(
        preview.binding.host_runtime_instance,
        donor_preview.binding.host_runtime_instance
    );
    assert!(
        receiver
            .apply_selected_vst3_preset(selected, &entry, donor_preview, File::open(path).unwrap())
            .is_err()
    );
    assert_eq!(receiver.workspace().session().project(), &original);
    assert_eq!(receiver.workspace().session().revision(), revision);
    assert_eq!(active_preset_endpoint(&receiver, processor).0, generation);
    assert_eq!(
        active_preset_endpoint(&receiver, processor).1.handle,
        endpoint.handle
    );
    let applied = receiver
        .apply_selected_vst3_preset(selected, &entry, &preview, File::open(path).unwrap())
        .unwrap();
    assert_eq!(
        applied.previous_digest,
        ContentDigest::sha256(&preset_blob(layout, 0.5))
    );
    assert_eq!(
        applied.adopted_digest,
        ContentDigest::sha256(&preset_blob(layout, 1.0))
    );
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
        endpoint.handle
    );
}

fn check_stopped_file_exchange(name: &str, layout: PresetLayout) {
    let scratch = Scratch(
        synvelis_test_support::test_tmp_dir().join(format!("sv1868-{name}-{}", std::process::id())),
    );
    std::fs::create_dir(&scratch.0).unwrap();
    let mut donor = Donor::new(&scratch.0.join("donor"), name);
    let class = PresetClassId::from_native_descriptor_id(donor.entry.descriptor.id).unwrap();
    let directory = scratch.0.join("exchange");
    let (path, receipt, preview) = stopped_export(&mut donor, layout, class, &directory);

    let mut twin = Donor::new(&scratch.0.join("twin"), name);
    stop_at_origin(&twin.app);
    twin.drain_at_stop();
    let actual = resume(&donor);
    let reference = resume(&twin);
    for (a, b) in actual.iter().zip(&reference) {
        assert_eq!(a.len(), b.len());
        assert!(
            a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits()),
            "export altered resumed PCM vs no-export twin"
        );
    }
    donor.owner_unchanged(&preset_blob(layout, 1.0), false);
    apply_file_receiver(
        &scratch.0.join("receiver"),
        name,
        layout,
        class,
        &path,
        &receipt,
        &preview,
    );
    assert_eq!(std::fs::read(path).unwrap(), expected_file(class, layout));
    assert_single_file(&directory);
    donor.owner_unchanged(&preset_blob(layout, 1.0), false);
}

#[test]
#[ignore = "requires exact current-lock actual VST3 Single + Linux held directory"]
fn real_stopped_processing_selected_vst3_file_exchange_single() {
    check_stopped_file_exchange("test_stateful_single", PresetLayout::Single);
}

#[test]
#[ignore = "requires exact current-lock actual VST3 Distributed + Linux held directory"]
fn real_stopped_processing_selected_vst3_file_exchange_distributed() {
    check_stopped_file_exchange("test_stateful", PresetLayout::Distributed);
}
