//! production explicit plugin registry の deterministic test。

#[path = "common/plugin_registry.rs"]
mod common;

use std::fs;
use std::path::PathBuf;

use synvelis_app::{
    ExplicitPluginArtifact, ExplicitPluginRegistry, PluginArtifactFormat, PluginRegistryError,
    parse_artifact_spec, parse_artifact_specs,
};

fn artifact(format: PluginArtifactFormat, path: PathBuf) -> ExplicitPluginArtifact {
    ExplicitPluginArtifact { format, path }
}

#[test]
fn parses_explicit_format_path_specs() {
    let parsed = parse_artifact_specs("vst3=C:/plugins/a.dll|clap=/plugins/b.clap")
        .expect("two explicit specs parse");
    assert_eq!(parsed[0].format, PluginArtifactFormat::Vst3);
    assert_eq!(parsed[0].path, PathBuf::from("C:/plugins/a.dll"));
    assert_eq!(parsed[1].format, PluginArtifactFormat::Clap);
    assert_eq!(parsed[1].path, PathBuf::from("/plugins/b.clap"));
}

#[test]
fn unsupported_format_is_typed_rejection() {
    assert!(matches!(
        parse_artifact_spec("au=C:/plugins/a.component"),
        Err(PluginRegistryError::UnsupportedFormat { .. })
    ));
    assert!(matches!(
        parse_artifact_spec("C:/plugins/a.vst3"),
        Err(PluginRegistryError::UnsupportedFormat { .. })
    ));
}

#[test]
fn missing_explicit_artifact_is_typed_rejection() {
    let missing = PathBuf::from("definitely-missing-sv176-plugin-artifact.dll");
    let error = ExplicitPluginRegistry::load([artifact(PluginArtifactFormat::Vst3, missing)])
        .expect_err("missing artifact must fail closed");
    assert!(matches!(
        error,
        PluginRegistryError::MissingArtifact {
            format: PluginArtifactFormat::Vst3,
            ..
        }
    ));
}

#[test]
fn invalid_binary_is_typed_load_rejection() {
    let path = std::env::temp_dir().join(format!(
        "sv176-invalid-plugin-{}-{}.bin",
        std::process::id(),
        "case"
    ));
    fs::write(&path, b"not a plugin binary").expect("write invalid artifact");
    let error = ExplicitPluginRegistry::load([artifact(PluginArtifactFormat::Vst3, path.clone())])
        .expect_err("invalid binary must fail closed");
    let _ = fs::remove_file(path);
    assert!(matches!(
        error,
        PluginRegistryError::Load {
            format: PluginArtifactFormat::Vst3,
            ..
        }
    ));
}

#[test]
fn vst3_fixture_records_descriptors_and_provenance() {
    let Some(path) = common::fixture_path("vst3").expect("fixture resolution is typed") else {
        eprintln!("NotRun: ruviform#630 VST3 fixture artifact is not built");
        return;
    };
    let sha = common::sha256_hex(&path).expect("fixture hashes");
    let registry =
        ExplicitPluginRegistry::load([artifact(PluginArtifactFormat::Vst3, path.clone())])
            .expect("explicit VST3 fixture loads");
    assert!(registry.entries().len() >= 2);
    for name in ["test_gain", "test_editor"] {
        let entry = registry
            .entries()
            .iter()
            .find(|entry| entry.descriptor.name == name)
            .unwrap_or_else(|| panic!("VST3 fixture missing {name}"));
        assert_eq!(entry.format, PluginArtifactFormat::Vst3);
        assert_eq!(entry.artifact_path, path);
        assert_ne!(entry.descriptor.id, "");
        assert_ne!(entry.descriptor.version, "");
        assert_eq!(
            entry
                .artifact_identity
                .as_ref()
                .map(ruviform_plugin_core::PluginArtifactIdentity::value),
            Some(sha.as_str())
        );
        assert!(entry.adapter_revision.is_some());
    }
}

#[test]
fn clap_fixture_records_descriptors_and_provenance() {
    let Some(path) = common::fixture_path("clap").expect("fixture resolution is typed") else {
        eprintln!("NotRun: ruviform#630 CLAP fixture artifact is not built");
        return;
    };
    let sha = common::sha256_hex(&path).expect("fixture hashes");
    let registry =
        ExplicitPluginRegistry::load([artifact(PluginArtifactFormat::Clap, path.clone())])
            .expect("explicit CLAP fixture loads");
    assert!(registry.entries().len() >= 2);
    for name in ["test_gain", "test_editor"] {
        let entry = registry
            .entries()
            .iter()
            .find(|entry| entry.descriptor.name == name)
            .unwrap_or_else(|| panic!("CLAP fixture missing {name}"));
        assert_eq!(entry.format, PluginArtifactFormat::Clap);
        assert_eq!(entry.artifact_path, path);
        assert_ne!(entry.descriptor.id, "");
        assert_ne!(entry.descriptor.version, "");
        assert_eq!(
            entry
                .artifact_identity
                .as_ref()
                .map(ruviform_plugin_core::PluginArtifactIdentity::value),
            Some(sha.as_str())
        );
        assert!(entry.adapter_revision.is_some());
    }
}

#[test]
fn scanned_factories_register_on_composition_host_type() {
    let Some(path) = common::fixture_path("vst3").expect("fixture resolution is typed") else {
        eprintln!("NotRun: ruviform#630 VST3 fixture artifact is not built");
        return;
    };
    let expected: Vec<String> = {
        let registry =
            ExplicitPluginRegistry::load([artifact(PluginArtifactFormat::Vst3, path.clone())])
                .expect("explicit VST3 fixture loads");
        registry
            .entries()
            .iter()
            .map(|entry| entry.descriptor.id.to_owned())
            .collect()
    };
    let registry = ExplicitPluginRegistry::load([artifact(PluginArtifactFormat::Vst3, path)])
        .expect("explicit VST3 fixture loads again");
    let mut host = ruviform_plugin_host::PluginHost::new();
    for plugin in registry.into_product_plugins() {
        host.register_factory(plugin.factory);
    }
    let reply = host
        .execute(ruviform_plugin_host::HostCommand::Scan)
        .expect("composition host scan");
    let ruviform_plugin_host::HostReply::Scanned(descriptors) = reply else {
        panic!("Scan returned an unexpected reply");
    };
    let actual: Vec<String> = descriptors
        .iter()
        .map(|descriptor| descriptor.id.to_owned())
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn duplicate_plugin_id_is_typed_rejection() {
    let Some(path) = common::fixture_path("vst3").expect("fixture resolution is typed") else {
        eprintln!("NotRun: ruviform#630 VST3 fixture artifact is not built");
        return;
    };
    let error = ExplicitPluginRegistry::load([
        artifact(PluginArtifactFormat::Vst3, path.clone()),
        artifact(PluginArtifactFormat::Vst3, path),
    ])
    .expect_err("the same artifact twice must duplicate every plugin id");
    assert!(matches!(error, PluginRegistryError::DuplicatePlugin { .. }));
}
