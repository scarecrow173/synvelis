use super::*;
use ruviform_plugin_core::{OwnedPluginDescriptor, PluginDescriptor};
use ruviform_plugin_vst3::preset::encode_v1;
use std::path::PathBuf;

const SELECTED: PluginDescriptor = PluginDescriptor {
    id: "0102030405060708090a0b0c0d0e0f10",
    name: "same displayed name",
    vendor: "fixture",
    version: "1",
    features: &[],
};

fn registered() -> PluginRegistryEntry {
    PluginRegistryEntry {
        format: PluginArtifactFormat::Vst3,
        artifact_path: PathBuf::from("not opened by inspection"),
        descriptor: SELECTED,
        artifact_identity: Some(PluginArtifactIdentity::BinarySha256("1".repeat(64))),
        adapter_revision: None,
    }
}

fn observed(registered: &PluginRegistryEntry) -> PluginProvenance {
    PluginProvenance {
        descriptor: ProvenanceField::scan_verified(OwnedPluginDescriptor::from(
            registered.descriptor,
        )),
        artifact: ProvenanceField::host_observed(registered.artifact_identity.clone().unwrap()),
        abi: ProvenanceField::host_observed("vst3".to_owned()),
        instance: ProvenanceField::host_observed(PluginInstanceIdentity {
            token: "actual instance".to_owned(),
        }),
        ..PluginProvenance::unsupported()
    }
}

#[test]
fn separate_component_and_loaded_binary_pins_are_required() {
    let registered = registered();
    let mut live = observed(&registered);
    assert_eq!(
        exact_target(&registered, &live).unwrap().1,
        component_class(SELECTED.id).unwrap()
    );

    let mut same_name = OwnedPluginDescriptor::from(SELECTED);
    same_name.id = "10".repeat(16);
    live.descriptor = ProvenanceField::scan_verified(same_name);
    assert!(matches!(
        exact_target(&registered, &live),
        Err(Vst3PresetPreviewError::SelectionMismatch)
    ));

    let mut live = observed(&registered);
    live.artifact =
        ProvenanceField::host_observed(PluginArtifactIdentity::BinarySha256("2".repeat(64)));
    assert!(matches!(
        exact_target(&registered, &live),
        Err(Vst3PresetPreviewError::SelectionMismatch)
    ));

    let mut live = observed(&registered);
    live.artifact = ProvenanceField::plugin_reported(registered.artifact_identity.clone().unwrap());
    assert!(matches!(
        exact_target(&registered, &live),
        Err(Vst3PresetPreviewError::SelectionMismatch)
    ));
}

#[test]
fn preset_selection_requires_a_live_instance_witness_not_static_scan_metadata() {
    let registered = registered();
    let mut live = observed(&registered);
    let identity = PluginInstanceIdentity {
        token: "same bytes regardless of provenance".into(),
    };
    for other in [
        ProvenanceField::scan_verified(identity.clone()),
        ProvenanceField::plugin_reported(identity.clone()),
        ProvenanceField::Value {
            value: identity.clone(),
            authority: ProvenanceAuthority::RegistrationDeclared,
        },
        ProvenanceField::Unknown,
        ProvenanceField::Unsupported,
    ] {
        live.instance = other;
        assert!(matches!(
            exact_target(&registered, &live),
            Err(Vst3PresetPreviewError::SelectionMismatch)
        ));
    }
    live.instance = ProvenanceField::host_observed(identity.clone());
    assert_eq!(exact_target(&registered, &live).unwrap().2, &identity);
}

#[test]
fn raw_adapter_component_id_uses_platform_order_not_display_name() {
    let id = if cfg!(windows) {
        "0403020106050807090a0b0c0d0e0f10"
    } else {
        "0102030405060708090a0b0c0d0e0f10"
    };
    let expected = PresetClassId([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    assert_eq!(component_class(id), Some(expected));
    assert!(component_class("same displayed name").is_none());
    assert!(component_class("z".repeat(32).as_str()).is_none());
}

#[test]
fn verified_input_is_bounded_and_keeps_independent_byte_and_state_digests() {
    let class = PresetClassId([7; 16]);
    for (layout, control) in [
        (PresetLayout::Single, &b""[..]),
        (PresetLayout::Distributed, &b"controller"[..]),
    ] {
        let mut framed = Vec::new();
        framed.extend_from_slice(&4u32.to_le_bytes());
        framed.extend_from_slice(b"test");
        framed.extend_from_slice(&u32::try_from(control.len()).unwrap().to_le_bytes());
        framed.extend_from_slice(control);
        let file = encode_v1(&framed, class, layout).unwrap();
        assert_eq!(
            inspect_input(file.as_slice(), class, layout).unwrap(),
            (sha256_hex(&file), sha256_hex(&framed)),
        );
        assert!(matches!(
            inspect_input(file.as_slice(), PresetClassId([8; 16]), layout),
            Err(Vst3PresetPreviewError::Decode(PresetError::ClassMismatch))
        ));
        if layout == PresetLayout::Distributed {
            assert!(matches!(
                inspect_input(file.as_slice(), class, PresetLayout::Single),
                Err(Vst3PresetPreviewError::Decode(PresetError::LayoutMismatch))
            ));
        }
        let mut invalid_chunks = file.clone();
        let directory =
            usize::try_from(i64::from_le_bytes(file[40..48].try_into().unwrap())).unwrap();
        invalid_chunks[directory + 8..directory + 12].copy_from_slice(b"Junk");
        assert!(matches!(
            inspect_input(invalid_chunks.as_slice(), class, layout),
            Err(Vst3PresetPreviewError::Decode(_))
        ));
        let mut malformed = file;
        malformed.truncate(47);
        assert!(matches!(
            inspect_input(malformed.as_slice(), class, layout),
            Err(Vst3PresetPreviewError::Decode(PresetError::InvalidFormat))
        ));
    }
    assert!(matches!(
        inspect_input(io::repeat(0), class, PresetLayout::Single),
        Err(Vst3PresetPreviewError::TooLarge)
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn explicit_linux_export_checks_both_layouts_and_never_replaces() {
    use synvelis_project::{
        CaptureObservation, PluginStateExternalDependencyEvidence, StateCaptureQuality,
    };

    let scratch = Scratch::new("preset-export");
    let parent = PublishParent::open_selected(&scratch.0).unwrap();
    let class = PresetClassId([3; 16]);
    for (layout, control, name) in [
        (PresetLayout::Single, &b""[..], "single.vstpreset"),
        (
            PresetLayout::Distributed,
            &b"ctrl"[..],
            "distributed.vstpreset",
        ),
    ] {
        let mut blob = 4u32.to_le_bytes().to_vec();
        blob.extend_from_slice(b"comp");
        blob.extend_from_slice(&u32::try_from(control.len()).unwrap().to_le_bytes());
        blob.extend_from_slice(control);
        let mut capture = PluginStateCapture {
            blob,
            achieved: StateCaptureQuality::BestEffort,
            observation: CaptureObservation {
                stable_boundary: false,
                processing: true,
            },
            external_dependencies: PluginStateExternalDependencyEvidence::Unknown,
            detail: None,
        };
        let leaf = OsStr::new(name);
        let path = scratch.0.join(name);

        assert!(matches!(
            publish_captured_preset(&parent, leaf, &capture, class, layout, || true),
            Err(Vst3PresetExportError::NotQuiescent)
        ));
        assert!(!path.exists());
        capture.achieved = StateCaptureQuality::Quiescent;
        capture.observation = CaptureObservation {
            stable_boundary: true,
            processing: false,
        };
        assert!(matches!(
            publish_captured_preset(&parent, leaf, &capture, class, layout, || false),
            Err(Vst3PresetExportError::SelectionChanged)
        ));
        assert!(!path.exists());
        let (_, digest) =
            publish_captured_preset(&parent, leaf, &capture, class, layout, || true).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(digest, sha256_hex(&bytes));
        assert_eq!(decode_v1(&bytes, class, layout).unwrap(), capture.blob);
        assert!(matches!(
            publish_captured_preset(&parent, leaf, &capture, class, layout, || true),
            Err(Vst3PresetExportError::Publish(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

#[cfg(target_os = "linux")]
struct Scratch(PathBuf);

#[cfg(target_os = "linux")]
impl Scratch {
    fn new(case: &str) -> Self {
        let path = synvelis_test_support::test_tmp_dir()
            .join(format!("sv1065-{case}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

#[cfg(target_os = "linux")]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const EXPECTED_PRODUCT_LIMIT: usize = 16 * 1024 * 1024;

// Independently construct canonical on-disk bytes as well as the expected RF
// length-framed state. Do not use either conversion under test for the oracle.
fn boundary_fixture(layout: PresetLayout, total: usize) -> (Vec<u8>, Vec<u8>) {
    let controller: &[u8] = match layout {
        PresetLayout::Single => b"",
        PresetLayout::Distributed => b"separate-controller",
        _ => panic!("unhandled fixture topology"),
    };
    let entries = if controller.is_empty() { 1_i32 } else { 2 };
    let directory = total - 8 - usize::try_from(entries).unwrap() * 20;
    let component_len = directory - 48 - controller.len();
    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(b"VST3");
    bytes.extend_from_slice(&1_i32.to_le_bytes());
    bytes.extend_from_slice(b"37373737373737373737373737373737");
    bytes.extend_from_slice(&i64::try_from(directory).unwrap().to_le_bytes());
    bytes.resize(48 + component_len, 0x5b);
    bytes[48] = 0x31;
    bytes[47 + component_len] = 0xc7;
    bytes.extend_from_slice(controller);
    assert_eq!(bytes.len(), directory);
    bytes.extend_from_slice(b"List");
    bytes.extend_from_slice(&entries.to_le_bytes());
    bytes.extend_from_slice(b"Comp");
    bytes.extend_from_slice(&48_i64.to_le_bytes());
    bytes.extend_from_slice(&i64::try_from(component_len).unwrap().to_le_bytes());
    if !controller.is_empty() {
        bytes.extend_from_slice(b"Cont");
        bytes.extend_from_slice(&i64::try_from(48 + component_len).unwrap().to_le_bytes());
        bytes.extend_from_slice(&i64::try_from(controller.len()).unwrap().to_le_bytes());
    }
    assert_eq!(bytes.len(), total);
    let mut state = Vec::with_capacity(component_len + controller.len() + 8);
    state.extend_from_slice(&u32::try_from(component_len).unwrap().to_le_bytes());
    state.extend_from_slice(&bytes[48..48 + component_len]);
    state.extend_from_slice(&u32::try_from(controller.len()).unwrap().to_le_bytes());
    state.extend_from_slice(controller);
    (bytes, state)
}

#[test]
fn valid_preset_preview_enforces_the_inclusive_file_limit_not_the_state_size() {
    let class = PresetClassId([0x37; 16]);
    for layout in [PresetLayout::Single, PresetLayout::Distributed] {
        for extra in [0, 1] {
            let (file, state) = boundary_fixture(layout, EXPECTED_PRODUCT_LIMIT + extra);
            // A genuinely valid SDK file on BOTH sides of the *product* limit,
            // not random invalid input which would be refused anyway.
            assert!(decode_v1(&file, class, layout).unwrap() == state);
            assert!(state.len() < EXPECTED_PRODUCT_LIMIT);
            let inspected = inspect_input(file.as_slice(), class, layout);
            if extra == 0 {
                assert_eq!(inspected.unwrap(), (sha256_hex(&file), sha256_hex(&state)));
            } else {
                assert!(matches!(inspected, Err(Vst3PresetPreviewError::TooLarge)));
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn explicit_preset_export_at_file_limit_and_one_over_preserves_the_destination() {
    use synvelis_project::{
        CaptureObservation, PluginStateExternalDependencyEvidence, StateCaptureQuality,
    };
    let dir = Scratch::new("preset-boundary");
    let parent = PublishParent::open_selected(&dir.0).unwrap();
    let class = PresetClassId([0x37; 16]);
    for (layout, name) in [
        (PresetLayout::Single, "single"),
        (PresetLayout::Distributed, "distributed"),
    ] {
        let leaf = OsStr::new(name);
        let make_capture = |blob| PluginStateCapture {
            blob,
            achieved: StateCaptureQuality::Quiescent,
            observation: CaptureObservation {
                stable_boundary: true,
                processing: false,
            },
            external_dependencies: PluginStateExternalDependencyEvidence::Unknown,
            detail: None,
        };
        let (expected, state) = boundary_fixture(layout, EXPECTED_PRODUCT_LIMIT);
        let (_, digest) =
            publish_captured_preset(&parent, leaf, &make_capture(state), class, layout, || true)
                .unwrap();
        assert_eq!(digest, sha256_hex(&expected));
        assert!(std::fs::read(dir.0.join(name)).unwrap() == expected);
        let (too_large, state) = boundary_fixture(layout, EXPECTED_PRODUCT_LIMIT + 1);
        assert!(decode_v1(&too_large, class, layout).unwrap() == state);
        drop(too_large);
        let capture = make_capture(state);
        let before = std::fs::read_dir(&dir.0).unwrap().count();
        for destination in [leaf, OsStr::new("never-created")] {
            assert!(matches!(
                publish_captured_preset(&parent, destination, &capture, class, layout, || panic!(
                    "oversized output reached publication"
                )),
                Err(Vst3PresetExportError::TooLarge)
            ));
        }
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), before);
        assert!(!dir.0.join("never-created").exists());
        assert!(std::fs::read(dir.0.join(name)).unwrap() == expected);
    }
}
