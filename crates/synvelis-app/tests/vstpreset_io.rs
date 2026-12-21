//! App preview boundary only. Real Single/Distributed ABI is covered by Player.
use std::io::{self, Read};
use std::path::PathBuf;

use ruviform_plugin_core::PluginDescriptor;
use ruviform_plugin_vst3::preset::PresetLayout;
use ruviform_ui::BackendReport;
use synvelis_app::SynvelisApp;
use synvelis_app::plugin_registry::{PluginArtifactFormat, PluginRegistryEntry};
use synvelis_app::vstpreset::Vst3PresetPreviewError;
use synvelis_project::PluginInstanceId;

struct UnreadableSelection;
impl Read for UnreadableSelection {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        panic!("a rejected selection must not open or read the preset");
    }
}

#[test]
fn missing_selected_instance_and_non_vst3_fail_before_reader_access() {
    let app = SynvelisApp::new(BackendReport::available("test", "0".to_owned()));
    let mut registered = PluginRegistryEntry {
        format: PluginArtifactFormat::Vst3,
        artifact_path: PathBuf::from("not present and must never be loaded"),
        descriptor: PluginDescriptor {
            id: "0102030405060708090a0b0c0d0e0f10",
            name: "fixture",
            vendor: "test",
            version: "1",
            features: &[],
        },
        artifact_identity: None,
        adapter_revision: None,
    };
    let selected = PluginInstanceId::new(17);
    assert!(matches!(
        app.inspect_selected_vst3_preset(
            selected,
            &registered,
            PresetLayout::Single,
            UnreadableSelection
        ),
        Err(Vst3PresetPreviewError::NotAttached)
    ));
    registered.format = PluginArtifactFormat::Clap;
    assert!(matches!(
        app.inspect_selected_vst3_preset(
            selected,
            &registered,
            PresetLayout::Single,
            UnreadableSelection
        ),
        Err(Vst3PresetPreviewError::WrongFormat)
    ));
}
