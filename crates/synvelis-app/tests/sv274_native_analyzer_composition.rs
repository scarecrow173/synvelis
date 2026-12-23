//! synvelis#274: production composition root が実 native Luau analyzer を
//! live registry 由来の public API model と一緒に使うことを pin する。

use std::collections::BTreeSet;

use synvelis_app::composition::compose_script_editor_authority;
use synvelis_workspace::script_editor::{
    AnalyzerError, ScriptAnalyzerStatus, ScriptEditorDocument,
};

fn production_document(
    text: &str,
    cursor: Option<usize>,
    authority: &synvelis_workspace::script_editor::ScriptEditorAuthority,
) -> ScriptEditorDocument {
    ScriptEditorDocument::open("production", "luau", text, cursor, Some(authority))
}

#[test]
fn production_authority_uses_native_luau_and_live_public_api_definitions() {
    let authority = compose_script_editor_authority().unwrap();

    let completion_source = "local f = synvelis";
    let mut completion_document =
        production_document(completion_source, Some(completion_source.len()), &authority);
    completion_document.analyze(Some(&authority)).unwrap();

    let ScriptAnalyzerStatus::Ready {
        analyzer_id,
        impl_version,
    } = completion_document.status()
    else {
        panic!(
            "production analysis did not become ready: {:?}",
            completion_document.status()
        );
    };
    assert_eq!(analyzer_id, "luau-analysis");
    assert!(impl_version.starts_with("synvelis-adapter/"));
    assert_ne!(analyzer_id, "fixture");
    assert_ne!(analyzer_id, "synvelis-luau-port");

    let revision = completion_document.revision().0;
    assert!(
        completion_document
            .completions()
            .iter()
            .all(|row| row.source_revision == revision)
    );
    assert!(
        !completion_document.api().is_empty(),
        "live public API model must not be empty"
    );
    let expected_generated: BTreeSet<String> = completion_document
        .api()
        .iter()
        .filter(|row| row.verdict == "invocable")
        .map(|row| {
            let pascal = row
                .name
                .split('_')
                .map(|segment| {
                    let mut chars = segment.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => String::new(),
                    }
                })
                .collect::<String>();
            format!("synvelis{pascal}")
        })
        .collect();
    assert!(
        !expected_generated.is_empty(),
        "live public API model has no invocable entries"
    );
    let generated: BTreeSet<&str> = completion_document
        .completions()
        .iter()
        .filter(|row| row.label.starts_with("synvelis"))
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(
        generated,
        expected_generated.iter().map(String::as_str).collect(),
        "generated completions must exactly match invocable public API definitions"
    );

    // The document can be opened before the composition root supplies an
    // authority. Its first real analysis must match a normally opened editor.
    let mut waiting = ScriptEditorDocument::open(
        "waiting",
        "luau",
        completion_source,
        Some(completion_source.len()),
        None,
    );
    assert_eq!(waiting.status(), &ScriptAnalyzerStatus::Unavailable);
    waiting.analyze(Some(&authority)).unwrap();
    assert_eq!(waiting.status(), completion_document.status());
    assert_eq!(waiting.api(), completion_document.api());
    assert_eq!(
        waiting.view().definitions,
        completion_document.view().definitions
    );
    let recovered: BTreeSet<&str> = waiting
        .completions()
        .iter()
        .filter(|row| row.label.starts_with("synvelis"))
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(recovered, generated);

    let mut type_document =
        production_document("local x: number = \"text\"\nreturn x", None, &authority);
    type_document.analyze(Some(&authority)).unwrap();
    assert!(
        type_document
            .diagnostics()
            .iter()
            .any(|row| row.kind == "type" && row.source_revision == type_document.revision().0),
        "native type diagnostic missing: {:?}",
        type_document.diagnostics()
    );
}

#[test]
fn production_composition_reports_unregistered_language_without_stopping_runtime() {
    let authority = compose_script_editor_authority().unwrap();
    let mut document = ScriptEditorDocument::open(
        "production-rhai",
        "rhai",
        "let x = 1;",
        None,
        Some(&authority),
    );

    assert!(matches!(
        document.analyze(Some(&authority)),
        Err(AnalyzerError::Unavailable)
    ));
    assert!(matches!(
        document.status(),
        ScriptAnalyzerStatus::Unavailable
    ));
}

#[test]
fn native_findings_disappear_on_port_loss_and_return_on_reattach() {
    let authority = compose_script_editor_authority().unwrap();
    let source = "local f = synvelis";
    let mut doc = production_document(source, Some(source.len()), &authority);
    doc.analyze(Some(&authority)).unwrap();
    let before = doc.view();
    assert!(
        before
            .completions
            .iter()
            .any(|row| row.label.starts_with("synvelis"))
    );
    assert_eq!(doc.analyze(None), Err(AnalyzerError::Unavailable));
    let unavailable = doc.view();
    assert_eq!(unavailable.status, ScriptAnalyzerStatus::Unavailable);
    assert!(unavailable.completions.is_empty());
    assert_eq!(unavailable.api, before.api);
    assert_eq!(unavailable.definitions, before.definitions);
    doc.analyze(Some(&authority)).unwrap();
    assert_eq!(doc.view(), before);
}
