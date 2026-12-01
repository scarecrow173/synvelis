//! 実 Luau.Analysis を通す Synvelis 解析ポートの契約テスト。

use serde_json::json;
use synvelis_script::{
    AnalyzeRequest, AnalyzerError, CompletionKind, Cursor, DefinitionInjection, DiagnosticKind,
    DiagnosticLevel, LuauStub, RegistrySnapshot, ScriptAnalyzer, ScriptApiModel, ScriptLanguageId,
    ScriptSource, ScriptSurfaceEntry, ScriptSurfaceSpec, ScriptVisibility, SourcePosition,
    SourceRevision, WantedCapabilities, verify_result_revision,
};
use synvelis_script_luau::LuauAnalyzer;

fn request(text: &str, revision: u64) -> AnalyzeRequest {
    let language = ScriptLanguageId::luau();
    AnalyzeRequest {
        source: ScriptSource {
            text: text.to_owned(),
            language: language.clone(),
            revision: SourceRevision(revision),
        },
        language,
        type_definitions: Vec::new(),
        wanted: WantedCapabilities {
            diagnostics: Some(DiagnosticLevel::SyntaxAndType),
            completion: false,
        },
        cursor: None,
    }
}

fn completion_request(text: &str, revision: u64) -> AnalyzeRequest {
    let mut request = request(text, revision);
    request.wanted.completion = true;
    request.cursor = Some(Cursor {
        byte_offset: text.len(),
    });
    request
}

#[test]
fn completion_kinds_and_byte_ranges_follow_native_results() {
    let analyzer = LuauAnalyzer::connect(true).unwrap();
    for (source, label, kind, start, end) in [
        (
            "-- \u{65e5}\r\nlocal alpha = 1\nlocal x = al",
            "alpha",
            CompletionKind::Binding,
            SourcePosition {
                line: 2,
                column: 10,
            },
            SourcePosition {
                line: 2,
                column: 12,
            },
        ),
        (
            "local t = { field = 1 }\nlocal x = t.fi",
            "field",
            CompletionKind::Property,
            SourcePosition {
                line: 1,
                column: 12,
            },
            SourcePosition {
                line: 1,
                column: 14,
            },
        ),
        (
            "local x = tr",
            "true",
            CompletionKind::Keyword,
            SourcePosition {
                line: 0,
                column: 10,
            },
            SourcePosition {
                line: 0,
                column: 12,
            },
        ),
    ] {
        let result = analyzer.analyze(&completion_request(source, 17)).unwrap();
        verify_result_revision(&result, SourceRevision(17)).unwrap();
        let candidates = result.completions.unwrap();
        let candidate = candidates
            .iter()
            .find(|c| c.label == label)
            .unwrap_or_else(|| panic!("候補 {label} がない: {candidates:?}"));
        assert_eq!(candidate.kind, kind);
        assert_eq!(candidate.replace_range.start, start);
        assert_eq!(candidate.replace_range.end, end);
        assert_eq!(candidate.source_revision, result.source_revision);
    }
}

#[test]
fn requests_reject_unavailable_capability_invalid_cursor_and_language_drift() {
    let disabled = LuauAnalyzer::connect(false).unwrap();
    assert!(!disabled.descriptor().capabilities.completion);
    let mut req = completion_request("-- \u{65e5}\nreturn 1", 1);
    assert!(matches!(
        disabled.analyze(&req),
        Err(AnalyzerError::Unsupported { capability }) if capability == "analyze.completion"
    ));
    let enabled = LuauAnalyzer::connect(true).unwrap();
    for byte_offset in [4, req.source.text.len() + 1] {
        req.cursor = Some(Cursor { byte_offset });
        assert!(matches!(
            enabled.analyze(&req),
            Err(AnalyzerError::InvalidRequest { .. })
        ));
    }
    req.cursor = None;
    assert!(matches!(
        enabled.analyze(&req),
        Err(AnalyzerError::InvalidRequest { .. })
    ));
    req.wanted.completion = false;
    req.source.language = ScriptLanguageId("rhai".to_owned());
    assert!(matches!(
        enabled.analyze(&req),
        Err(AnalyzerError::InvalidRequest { .. })
    ));
}

#[test]
fn generated_snapshot_rejects_drift_and_never_completes_excluded_entries() {
    let snapshot: RegistrySnapshot = serde_json::from_str(include_str!(
        "../../synvelis-script/tests/fixtures/registry_snapshot.json"
    ))
    .unwrap();
    let entry = |name: &str, id: &str, major: u32, visibility: &str| {
        serde_json::from_value::<ScriptSurfaceEntry>(json!({
            "name": name,
            "capability": {"id": id, "version": {"major": major, "minor": 0}},
            "visibility": visibility
        }))
        .unwrap()
    };
    let mut surface = ScriptSurfaceSpec {
        schema_version: synvelis_script::SURFACE_SCHEMA_VERSION,
        entries: vec![
            entry("offered", "synvelis.transport.play", 1, "public"),
            entry("withheld", "synvelis.transport.play", 1, "hidden"),
            entry("withdrawn", "synvelis.old.thing", 1, "public"),
            entry("inactive", "synvelis.legacy.thing", 1, "public"),
            entry("versioned", "synvelis.transport.play", 2, "public"),
        ],
    };
    let injection = |surface: &ScriptSurfaceSpec| {
        let model = ScriptApiModel::build(&snapshot, surface).unwrap();
        DefinitionInjection::from_stub(&LuauStub::generate(&model).unwrap())
    };
    let mut req = completion_request("local f = synvelis", 42);
    req.type_definitions = vec![injection(&surface).type_definition()];
    let analyzer = LuauAnalyzer::connect(true).unwrap();
    let completions = analyzer.analyze(&req).unwrap().completions.unwrap();
    assert!(completions.iter().any(|c| c.label == "synvelisOffered"));
    for excluded in [
        "synvelisWithheld",
        "synvelisWithdrawn",
        "synvelisInactive",
        "synvelisVersioned",
    ] {
        assert!(completions.iter().all(|c| c.label != excluded));
    }

    req.source.revision = SourceRevision(43);
    assert_eq!(
        analyzer.analyze(&req).unwrap().source_revision,
        SourceRevision(43)
    );
    surface.entries[0].visibility = ScriptVisibility::Hidden;
    req.type_definitions = vec![injection(&surface).type_definition()];
    assert!(
        matches!(analyzer.analyze(&req), Err(AnalyzerError::InvalidRequest { reason }) if reason.contains("snapshot changed"))
    );
    let fresh = LuauAnalyzer::connect(true).unwrap();
    let candidates = fresh.analyze(&req).unwrap().completions.unwrap();
    assert!(candidates.iter().all(|c| c.label != "synvelisOffered"));

    req.type_definitions.clear();
    assert!(matches!(
        analyzer.analyze(&req),
        Err(AnalyzerError::InvalidRequest { .. })
    ));
}

#[test]
fn native_type_diagnostics_echo_the_analyzed_revision() {
    let analyzer = LuauAnalyzer::connect(false).unwrap();
    let result = analyzer
        .analyze(&request("local x: number = \"text\"\nreturn x", 52))
        .unwrap();
    assert_eq!(result.source_revision, SourceRevision(52));
    assert!(result.completions.is_none());
    assert!(result.diagnostics.iter().any(|diagnostic| {
        diagnostic.kind == DiagnosticKind::Type
            && diagnostic.source_revision == result.source_revision
            && diagnostic.range.start.line == 0
    }));
}
