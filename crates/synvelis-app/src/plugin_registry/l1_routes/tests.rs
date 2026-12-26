use serde_json::{Value, json};

use super::*;

fn route_row(runner: &Path) -> Value {
    json!({
        "format": "vst3",
        "descriptor": "org.example.selected",
        "artifact_sha256": "a".repeat(64),
        "runner": runner,
        "runner_sha256": "b".repeat(64),
    })
}

fn parse_rows(rows: &[Value]) -> Result<ProductL1Routes, ProductL1RouteError> {
    ProductL1Routes::parse(&serde_json::to_string(rows).unwrap())
}

#[test]
fn empty_selection_preserves_the_empty_l0_composition() {
    for config in [
        ProductL1Routes::default(),
        ProductL1Routes::parse("[]").unwrap(),
    ] {
        let composition = config
            .compose(ExplicitPluginRegistry::load([]).unwrap())
            .unwrap();
        assert_eq!(composition.plugins.len(), 0);
        assert_eq!(composition.out_of_process.len(), 0);
        assert_eq!(composition.boundaries.len(), 0);
    }
}

#[test]
fn malformed_or_duplicate_explicit_routes_fail_before_file_io() {
    let runner = std::env::temp_dir().join("no-runner-is-opened-during-parse");
    let row = route_row(&runner);
    assert!(parse_rows(std::slice::from_ref(&row)).is_ok());
    assert_eq!(
        parse_rows(&[row.clone(), row.clone()]).err(),
        Some(ProductL1RouteError::InvalidConfiguration)
    );
    for (key, value) in [
        ("format", json!("au")),
        ("descriptor", json!("")),
        ("artifact_sha256", json!("not-a-digest")),
        ("runner", json!("relative.exe")),
        ("runner_sha256", json!("F".repeat(64))),
        ("unrecognized", json!(1)),
    ] {
        let mut invalid = row.clone();
        invalid[key] = value;
        assert_eq!(
            parse_rows(&[invalid]).err(),
            Some(ProductL1RouteError::InvalidConfiguration),
            "{key}"
        );
    }
    assert_eq!(
        ProductL1Routes::parse(&" ".repeat(MAX_CONFIG_BYTES + 1)).err(),
        Some(ProductL1RouteError::InvalidConfiguration)
    );
    assert_eq!(
        ProductL1Routes::parse("{}").err(),
        Some(ProductL1RouteError::InvalidConfiguration)
    );
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_project_descriptor_without_registered_artifact_cannot_create_a_route() {
    let config = parse_rows(&[route_row(&std::env::temp_dir().join("not-provisioned"))]).unwrap();
    assert_eq!(
        config
            .compose(ExplicitPluginRegistry::load([]).unwrap())
            .err(),
        Some(ProductL1RouteError::UnregisteredDescriptor(
            "org.example.selected".to_owned()
        ))
    );
}

#[cfg(any(target_os = "linux", windows))]
mod actual;
