//! SV-SCRIPT-04 (synvelis#274) — Script Editor document model tests.
//!
//! Covers the consumer-side stale-rejection contract (F-14): results
//! are accepted only at the current revision against the pinned
//! definition digests; delayed responses, unsolicited results, and
//! model/stub drift are all rejected typed. Also covers the
//! `ScriptApiModel` verdict projection (Hidden never leaks) and the
//! tolerant `ViewState::script_editor` persistence decode.

use synvelis_automation::analyzer::{AnalyzerRegistry, LuauPortAnalyzer};
use synvelis_gateway::{CapabilityId, CapabilityRef, CapabilityVersion};
use synvelis_script::{
    AnalyzerDescriptor, AnalyzerError, DefinitionInjection, DiagnosticLevel, LuauStub,
    RegistrySnapshot, ScriptApiModel, ScriptBackendVersion, ScriptLanguageId, ScriptSurfaceEntry,
    ScriptSurfaceSpec, ScriptVisibility, SourceRevision, WantedCapabilities,
};
use synvelis_workspace::script_editor::ScriptEditorAuthority;
use synvelis_workspace::{
    ScriptAnalyzerStatus, ScriptEditorDocument, ScriptEditorError, ScriptEditorViewState,
    ViewState, project_script_api,
};

#[test]
fn editor_authority_dispatches_through_registry_without_runtime() {
    let mut registry = AnalyzerRegistry::new();
    registry
        .register(Box::new(LuauPortAnalyzer::new()))
        .unwrap();
    let authority = ScriptEditorAuthority::new(&model_for(false), move |request| {
        registry.analyze_described(request)
    })
    .unwrap();
    let mut luau =
        ScriptEditorDocument::open("main", "luau", "synvelisAddNote()", None, Some(&authority));
    luau.analyze(Some(&authority)).unwrap();
    assert!(matches!(luau.status(), ScriptAnalyzerStatus::Ready { .. }));
    assert!(
        luau.diagnostics()
            .iter()
            .any(|row| row.code == "wrong-arity")
    );
    assert!(luau.view().definitions.is_some());
    let mut rhai = ScriptEditorDocument::open("script", "rhai", "", None, Some(&authority));
    assert_eq!(
        rhai.analyze(Some(&authority)),
        Err(AnalyzerError::Unavailable)
    );
    assert_eq!(rhai.status(), &ScriptAnalyzerStatus::Unavailable);
    assert_eq!(rhai.pending_count(), 0);
}

#[test]
fn reanalysis_uses_the_current_authority_without_reopening_or_editing() {
    let authority = |model: &ScriptApiModel| {
        let mut registry = AnalyzerRegistry::new();
        registry
            .register(Box::new(LuauPortAnalyzer::new()))
            .unwrap();
        ScriptEditorAuthority::new(model, move |request| registry.analyze_described(request))
            .unwrap()
    };
    let old = authority(&model_for(false));
    let mut updated_surface = surface(false);
    let play = updated_surface
        .entries
        .iter_mut()
        .find(|entry| entry.name == "play")
        .unwrap();
    play.visibility = ScriptVisibility::Hidden;
    let updated = authority(&ScriptApiModel::build(&snapshot(), &updated_surface).unwrap());
    let source = "synvelisPlay";
    let mut doc =
        ScriptEditorDocument::open("song", "luau", source, Some(source.len()), Some(&old));
    doc.analyze(Some(&old)).unwrap();
    assert!(doc.api().iter().any(|row| row.name == "play"));
    assert!(doc.completions().iter().any(|row| row.label == source));
    let before = doc.view();
    let (old_ticket, _) = doc.begin_tracked(wanted()).unwrap();

    doc.analyze(Some(&updated)).unwrap();
    let after = doc.view();
    assert_eq!(after.text, before.text);
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.cursor, before.cursor);
    assert_ne!(after.definitions, before.definitions);
    assert!(after.api.iter().any(|row| row.name == "addNote"));
    assert!(!after.api.iter().any(|row| row.name == "play"));
    assert!(!after.completions.iter().any(|row| row.label == source));
    assert!(
        after
            .diagnostics
            .iter()
            .any(|row| row.code == "unknown-api")
    );

    assert_eq!(
        doc.finish_tracked(&old_ticket, Err(AnalyzerError::Unavailable)),
        Err(ScriptEditorError::StaleResult)
    );
    assert_eq!(doc.view(), after);
}

#[test]
fn failed_current_reanalysis_retires_findings_without_touching_source_or_newer_results() {
    let mut doc = analyzed_document();
    let before = doc.view();
    assert!(!before.diagnostics.is_empty() && !before.completions.is_empty());
    let (late, _) = doc.begin_tracked(wanted()).unwrap();
    let (current, _) = doc.begin_tracked(wanted()).unwrap();
    assert_eq!(
        doc.finish_tracked(&current, Err(AnalyzerError::Unavailable)),
        Err(ScriptEditorError::Analyzer(AnalyzerError::Unavailable))
    );
    let failed = doc.view();
    assert_eq!(failed.status, ScriptAnalyzerStatus::Unavailable);
    assert!(failed.diagnostics.is_empty() && failed.completions.is_empty());
    assert_eq!(failed.text, before.text);
    assert_eq!(failed.cursor, before.cursor);
    assert_eq!(failed.revision, before.revision);
    assert_eq!(failed.api, before.api);
    assert_eq!(failed.definitions, before.definitions);

    let (retry, _) = doc.begin_tracked(wanted()).unwrap();
    doc.finish_tracked(&retry, Ok((response("fresh"), descriptor())))
        .unwrap();
    let recovered = doc.view();
    assert_eq!(recovered.completions[0].label, "fresh");
    assert_eq!(recovered.diagnostics, before.diagnostics);
    assert_eq!(
        doc.finish_tracked(&late, Err(AnalyzerError::Unavailable)),
        Err(ScriptEditorError::StaleResult)
    );
    assert_eq!(doc.view(), recovered);

    let (current, _) = doc.begin_tracked(wanted()).unwrap();
    let mut malformed = response("wrong revision");
    malformed.source_revision = SourceRevision(99);
    assert_eq!(
        doc.finish_tracked(&current, Ok((malformed, descriptor()))),
        Err(ScriptEditorError::StaleResult)
    );
    assert_eq!(doc.status(), &ScriptAnalyzerStatus::Stale);
    assert!(doc.diagnostics().is_empty() && doc.completions().is_empty());
}

fn vid(text: &str) -> CapabilityId {
    CapabilityId::new(text).expect("fixture capability id")
}

fn entry(name: &str, id: &str, visibility: ScriptVisibility) -> ScriptSurfaceEntry {
    ScriptSurfaceEntry {
        name: name.to_owned(),
        capability: CapabilityRef {
            id: vid(id),
            version: CapabilityVersion::new(1, 0),
        },
        visibility,
        description: None,
    }
}

fn surface(extra_hidden: bool) -> ScriptSurfaceSpec {
    let mut entries = vec![
        entry(
            "addNote",
            "synvelis.midi.add-note",
            ScriptVisibility::Public,
        ),
        entry("play", "synvelis.transport.play", ScriptVisibility::Public),
        entry(
            "legacyOp",
            "synvelis.legacy.thing",
            ScriptVisibility::Public,
        ),
        entry("oldOp", "synvelis.old.thing", ScriptVisibility::Public),
        ScriptSurfaceEntry {
            name: "wrongVer".to_owned(),
            capability: CapabilityRef {
                id: vid("synvelis.midi.add-note"),
                version: CapabilityVersion::new(9, 9),
            },
            visibility: ScriptVisibility::Public,
            description: None,
        },
    ];
    if extra_hidden {
        // A second surface doc → different surface/model/stub digests.
        entries.push(entry(
            "trackInfo",
            "synvelis.query.track-info",
            ScriptVisibility::Public,
        ));
    }
    entries.push(entry(
        "hiddenOp",
        "synvelis.midi.add-note",
        ScriptVisibility::Hidden,
    ));
    ScriptSurfaceSpec {
        schema_version: synvelis_script::SURFACE_SCHEMA_VERSION,
        entries,
    }
}

fn snapshot() -> RegistrySnapshot {
    serde_json::from_str(include_str!(
        "../../synvelis-script/tests/fixtures/registry_snapshot.json"
    ))
    .expect("snapshot fixture parses")
}

fn injection_for(hidden_extra: bool) -> DefinitionInjection {
    let model =
        ScriptApiModel::build(&snapshot(), &surface(hidden_extra)).expect("fixture model builds");
    let stub = LuauStub::generate(&model).expect("fixture stub generates");
    DefinitionInjection::from_stub(&stub)
}

fn model_for(hidden_extra: bool) -> ScriptApiModel {
    ScriptApiModel::build(&snapshot(), &surface(hidden_extra)).expect("model")
}

fn doc() -> ScriptEditorDocument {
    ScriptEditorDocument::new("main", ScriptLanguageId::luau())
}

fn descriptor() -> AnalyzerDescriptor {
    AnalyzerDescriptor {
        analyzer_id: "synvelis-luau-port".to_owned(),
        language: ScriptLanguageId::luau(),
        version: ScriptBackendVersion {
            impl_version: "0.1.0".to_owned(),
            contract_version: 1,
        },
        capabilities: synvelis_script::AnalyzerCapabilities {
            diagnostics: DiagnosticLevel::SyntaxAndType,
            completion: true,
            max_source_bytes: 0,
            supported_languages: vec![ScriptLanguageId::luau()],
        },
    }
}

fn wanted() -> WantedCapabilities {
    WantedCapabilities {
        diagnostics: Some(DiagnosticLevel::SyntaxAndType),
        completion: true,
    }
}

#[test]
fn edit_bumps_revision_and_marks_dirty() {
    let mut doc = doc();
    doc.edit("local x = 1");
    assert_eq!(doc.revision(), SourceRevision(1));
    doc.set_definitions(&injection_for(false));
    let (ticket, req) = doc.begin_tracked(wanted()).unwrap();
    // Simulate an accepted result at rev 1 via a fabricated result.
    let result = synvelis_script::AnalyzeResult {
        source_revision: SourceRevision(1),
        diagnostics: vec![],
        completions: None,
    };
    doc.finish_tracked(&ticket, Ok((result, descriptor())))
        .unwrap();
    assert!(matches!(doc.status(), ScriptAnalyzerStatus::Ready { .. }));

    doc.edit("local x = 2");
    assert_eq!(doc.revision(), SourceRevision(2));
    assert_eq!(doc.status(), &ScriptAnalyzerStatus::Dirty);
    assert_eq!(req.source.revision, SourceRevision(1));
}

#[test]
fn delayed_result_is_rejected_as_stale() {
    let mut doc = doc();
    doc.edit("synvelisNope()");
    let (ticket, _) = doc.begin_tracked(wanted()).unwrap();
    // User edits again before the async result arrives.
    doc.edit("synvelisNope() -- edited");
    assert_eq!(doc.revision(), SourceRevision(2));

    // The analyzer answers for revision 1 — stale on arrival (F-14).
    let stale = synvelis_script::AnalyzeResult {
        source_revision: SourceRevision(1),
        diagnostics: vec![],
        completions: None,
    };
    let err = doc
        .finish_tracked(&ticket, Ok((stale, descriptor())))
        .expect_err("stale revision rejects");
    assert_eq!(err, ScriptEditorError::StaleResult);
    assert_eq!(doc.status(), &ScriptAnalyzerStatus::Stale);
    assert_eq!(doc.diagnostics(), &[]);
}

#[test]
fn unsolicited_result_is_rejected() {
    let mut doc = doc();
    doc.edit("x");
    let (ticket, _) = doc.begin_tracked(wanted()).unwrap();
    doc.finish_tracked(&ticket, Ok((response("accepted"), descriptor())))
        .unwrap();
    let before = doc.view();
    let err = doc
        .finish_tracked(&ticket, Ok((response("duplicate"), descriptor())))
        .expect_err("settled ticket rejects repeated delivery");
    assert!(matches!(err, ScriptEditorError::UnsolicitedResult { .. }));
    assert_eq!(doc.view(), before);
}

#[test]
fn definition_digest_drift_rejects_in_flight_result() {
    let mut doc = doc();
    doc.edit("synvelisPlay()");
    doc.set_definitions(&injection_for(false));
    let (ticket, _) = doc.begin_tracked(wanted()).unwrap();

    // Registry/model updated → new stub digests installed before the
    // in-flight result lands.
    doc.set_definitions(&injection_for(true));
    assert_ne!(
        injection_for(false).model_digest,
        injection_for(true).model_digest
    );

    let result = synvelis_script::AnalyzeResult {
        source_revision: SourceRevision(1),
        diagnostics: vec![],
        completions: None,
    };
    let err = doc
        .finish_tracked(&ticket, Ok((result, descriptor())))
        .expect_err("digest drift is stale");
    assert_eq!(err, ScriptEditorError::StaleResult);
    assert_eq!(doc.status(), &ScriptAnalyzerStatus::Stale);
}

#[test]
fn apply_error_maps_typed_vocabulary() {
    let mut doc = doc();
    doc.edit("x");
    let mut publish = |error: AnalyzerError| {
        let (ticket, _) = doc.begin_tracked(wanted()).unwrap();
        assert_eq!(
            doc.finish_tracked(&ticket, Err(error.clone())),
            Err(ScriptEditorError::Analyzer(error))
        );
        doc.status().clone()
    };
    assert_eq!(
        publish(AnalyzerError::Unavailable),
        ScriptAnalyzerStatus::Unavailable
    );
    assert_eq!(
        publish(AnalyzerError::Unsupported {
            capability: "completion".to_owned()
        }),
        ScriptAnalyzerStatus::Unsupported {
            capability: "completion".to_owned()
        }
    );
    assert!(matches!(
        publish(AnalyzerError::VersionMismatch {
            field: "contract_version".to_owned(),
            expected: "1".to_owned(),
            actual: "0".to_owned(),
        }),
        ScriptAnalyzerStatus::Rejected { .. }
    ));
}

fn analyzed_document() -> ScriptEditorDocument {
    let mut doc = doc();
    doc.edit("local r = synvelisNope()\n");
    doc.set_definitions(&injection_for(false));
    let (ticket, _) = doc.begin_tracked(wanted()).unwrap();

    doc.finish_tracked(&ticket, Ok((response("synvelisPlay"), descriptor())))
        .unwrap();
    doc
}

fn response(label: &str) -> synvelis_script::AnalyzeResult {
    synvelis_script::AnalyzeResult {
        source_revision: SourceRevision(1),
        diagnostics: vec![synvelis_script::Diagnostic {
            severity: synvelis_script::DiagnosticSeverity::Error,
            kind: synvelis_script::DiagnosticKind::Type,
            code: "unknown-api".to_owned(),
            message: "unknown script api \"synvelisNope\"".to_owned(),
            range: synvelis_script::SourceRange {
                start: synvelis_script::SourcePosition {
                    line: 0,
                    column: 10,
                },
                end: synvelis_script::SourcePosition {
                    line: 0,
                    column: 22,
                },
            },
            source_revision: SourceRevision(1),
        }],
        completions: Some(vec![synvelis_script::Completion {
            label: label.to_owned(),
            kind: synvelis_script::CompletionKind::GeneratedFunction,
            detail: Some("synvelisPlay(project, args, consistency): PlayOutput".to_owned()),
            insert_text: None,
            replace_range: synvelis_script::SourceRange {
                start: synvelis_script::SourcePosition { line: 0, column: 0 },
                end: synvelis_script::SourcePosition { line: 0, column: 8 },
            },
            source_revision: SourceRevision(1),
        }]),
    }
}

#[test]
fn latest_request_wins_same_revision_in_both_delivery_orders() {
    for newer_first in [false, true] {
        let mut d = doc();
        d.edit("example()");
        d.set_definitions(&injection_for(false));
        let (a, first) = d.begin_tracked(wanted()).unwrap();
        d.set_definitions(&injection_for(true));
        let (b, second) = d.begin_tracked(wanted()).unwrap();
        assert_eq!(first.source.revision, second.source.revision);
        assert_eq!(d.pending_count(), 1);
        let reject_old = |d: &mut ScriptEditorDocument| {
            let before = d.view();
            for outcome in [
                Ok((response("old"), descriptor())),
                Err(AnalyzerError::Unavailable),
            ] {
                assert_eq!(
                    d.finish_tracked(&a, outcome),
                    Err(ScriptEditorError::StaleResult)
                );
                assert_eq!(d.view(), before);
            }
        };
        if !newer_first {
            reject_old(&mut d);
            assert_eq!(d.pending_count(), 1);
        }
        d.finish_tracked(&b, Ok((response("new"), descriptor())))
            .unwrap();
        if newer_first {
            reject_old(&mut d);
        }
        assert_eq!(d.pending_count(), 0);
        assert_eq!(d.completions().len(), 1);
        assert_eq!(d.completions()[0].label, "new");
        assert!(matches!(d.status(), ScriptAnalyzerStatus::Ready { .. }));
    }
}

#[test]
fn ticket_never_crosses_a_document_lifetime() {
    let mut other = doc();
    other.edit("same");
    let (foreign, _) = other.begin_tracked(wanted()).unwrap();
    let mut reopened = doc();
    reopened.edit("same");
    let (own, _) = reopened.begin_tracked(wanted()).unwrap();
    assert_eq!(
        reopened.finish_tracked(&foreign, Err(AnalyzerError::Unavailable)),
        Err(ScriptEditorError::StaleResult)
    );
    drop(other);
    assert_eq!(
        reopened.finish_tracked(&foreign, Ok((response("wrong"), descriptor()))),
        Err(ScriptEditorError::StaleResult)
    );
    assert_eq!(reopened.pending_count(), 1);
    reopened
        .finish_tracked(&own, Ok((response("right"), descriptor())))
        .unwrap();
    assert_eq!(reopened.completions()[0].label, "right");
}

#[test]
fn cursor_and_definition_round_trips_invalidate_only_the_old_request() {
    let mut d = doc();
    d.edit("example()");
    d.set_definitions(&injection_for(false));
    let (a, _) = d.begin_tracked(wanted()).unwrap();
    d.set_definitions(&injection_for(true));
    d.set_definitions(&injection_for(false));
    assert_eq!(
        d.finish_tracked(&a, Ok((response("old"), descriptor()))),
        Err(ScriptEditorError::StaleResult)
    );
    let cursor = |byte_offset| Some(synvelis_script::Cursor { byte_offset });
    d.set_cursor(cursor(2));
    let (b, _) = d.begin_tracked(wanted()).unwrap();
    d.set_cursor(cursor(4));
    d.set_cursor(cursor(2));
    assert_eq!(
        d.finish_tracked(&b, Err(AnalyzerError::Unavailable)),
        Err(ScriptEditorError::StaleResult)
    );
    let (c, _) = d.begin_tracked(wanted()).unwrap();
    d.set_cursor(cursor(4));
    let (latest, _) = d.begin_tracked(wanted()).unwrap();
    assert_eq!(
        d.finish_tracked(&c, Ok((response("old"), descriptor()))),
        Err(ScriptEditorError::StaleResult)
    );
    assert_eq!(d.completions(), &[]);
    d.set_cursor(cursor(4));
    d.set_definitions(&injection_for(false));
    d.finish_tracked(&latest, Ok((response("new"), descriptor())))
        .unwrap();
    assert_eq!(d.completions()[0].label, "new");
    assert_eq!(d.revision(), SourceRevision(1));
    d.set_cursor(cursor(1));
    assert_eq!(d.completions(), &[]);
    assert_eq!(d.diagnostics().len(), 1);
}

#[test]
fn repeated_same_input_and_changed_wanted_use_distinct_tickets() {
    let mut d = doc();
    d.edit("example()");
    let (first, _) = d.begin_tracked(wanted()).unwrap();
    let (second, _) = d.begin_tracked(wanted()).unwrap();
    assert_eq!(
        d.finish_tracked(&first, Err(AnalyzerError::Unavailable)),
        Err(ScriptEditorError::StaleResult)
    );
    let (latest, _) = d
        .begin_tracked(WantedCapabilities {
            diagnostics: Some(DiagnosticLevel::SyntaxAndType),
            completion: false,
        })
        .unwrap();
    assert_eq!(
        d.finish_tracked(&second, Ok((response("not-wanted"), descriptor()))),
        Err(ScriptEditorError::StaleResult)
    );
    assert_eq!(d.pending_count(), 1);
    let mut result = response("omitted");
    result.completions = None;
    d.finish_tracked(&latest, Ok((result, descriptor())))
        .unwrap();
    assert_eq!(d.completions(), &[]);
    assert_eq!(d.diagnostics().len(), 1);
    assert_eq!(d.pending_count(), 0);
}

#[test]
fn mismatched_projection_rows_are_rejected_atomically() {
    let mut d = doc();
    d.edit("example()");
    for part in 0..3 {
        let mut result = response("outdated");
        match part {
            0 => result.source_revision = SourceRevision(0),
            1 => result.diagnostics[0].source_revision = SourceRevision(0),
            _ => result.completions.as_mut().unwrap()[0].source_revision = SourceRevision(0),
        }
        let (ticket, _) = d.begin_tracked(wanted()).unwrap();
        assert_eq!(
            d.finish_tracked(&ticket, Ok((result, descriptor()))),
            Err(ScriptEditorError::StaleResult)
        );
        assert_eq!(d.pending_count(), 0);
        assert_eq!(d.completions(), &[]);
        assert_eq!(d.diagnostics(), &[]);
    }
}

#[test]
fn accepted_result_projects_rows_and_ready_status() {
    let doc = analyzed_document();
    assert_eq!(doc.diagnostics().len(), 1);
    assert_eq!(doc.diagnostics()[0].severity, "error");
    assert_eq!(doc.diagnostics()[0].code, "unknown-api");
    assert_eq!(doc.completions().len(), 1);
    assert_eq!(doc.completions()[0].kind, "generated-function");
    assert!(matches!(doc.status(), ScriptAnalyzerStatus::Ready { .. }));

    let view = doc.view();
    assert_eq!(view.revision, 1);
    assert_eq!(view.language, "luau");
    assert_eq!(view.text, "local r = synvelisNope()\n");
    assert_eq!(view.diagnostics.len(), 1);
    assert!(!view.analyzer_failed());
}

#[test]
fn source_edit_discards_accepted_rows_but_preserves_the_new_document() {
    let mut doc = analyzed_document();
    let next = "local x = 2";
    doc.edit(next);

    let view = doc.view();
    assert_eq!(view.text, next);
    assert_eq!(view.revision, 2);
    assert_eq!(view.status, ScriptAnalyzerStatus::Dirty);
    assert_eq!(view.diagnostics.as_slice(), &[]);
    assert_eq!(view.completions.as_slice(), &[]);
}

#[test]
fn definition_refresh_only_discards_rows_when_the_pins_change() {
    let mut doc = analyzed_document();
    let before = doc.view();
    doc.set_definitions(&injection_for(false));
    assert_eq!(doc.view(), before, "unchanged pins keep accepted results");

    let (ticket, request) = doc.begin_tracked(wanted()).unwrap();
    doc.set_definitions(&injection_for(true));
    let view = doc.view();
    assert_eq!(view.text, before.text);
    assert_eq!(view.revision, before.revision);
    assert_ne!(view.definitions, before.definitions);
    assert_eq!(view.status, ScriptAnalyzerStatus::Dirty);
    assert_eq!(view.completions.as_slice(), &[]);
    assert_eq!(view.diagnostics.as_slice(), &[]);

    let late = synvelis_script::AnalyzeResult {
        source_revision: request.source.revision,
        diagnostics: vec![],
        completions: None,
    };
    assert_eq!(
        doc.finish_tracked(&ticket, Ok((late, descriptor()))),
        Err(ScriptEditorError::StaleResult)
    );
    assert_eq!(doc.pending_count(), 0);
    assert_eq!(doc.view().completions.as_slice(), &[]);
}

#[test]
fn api_projection_shows_verdicts_and_never_leaks_hidden() {
    let rows = project_script_api(&model_for(false));
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert!(names.contains(&"addNote"));
    assert!(names.contains(&"play"));
    assert!(names.contains(&"legacyOp"));
    assert!(names.contains(&"oldOp"));
    assert!(names.contains(&"wrongVer"));
    // Hidden entries are never projected.
    assert!(!names.contains(&"hiddenOp"));

    let verdict_of = |name: &str| {
        rows.iter()
            .find(|r| r.name == name)
            .map(|r| r.verdict.as_str())
            .unwrap()
    };
    assert_eq!(verdict_of("play"), "invocable");
    assert_eq!(verdict_of("legacyOp"), "disabled");
    assert_eq!(verdict_of("oldOp"), "retired");
    assert_eq!(verdict_of("wrongVer"), "unsupported-version");
}

#[test]
fn view_state_selections_and_tolerant_decode() {
    let mut state = ScriptEditorViewState::default();
    assert!(state.show_api);
    state.apply(&synvelis_workspace::ScriptEditorViewAction::SelectDiagnostic { index: 2 });
    state.apply(&synvelis_workspace::ScriptEditorViewAction::SelectApi { index: 1 });
    state.apply(&synvelis_workspace::ScriptEditorViewAction::ToggleApi);
    assert_eq!(state.selected_diagnostic, Some(2));
    assert_eq!(state.selected_api, Some(1));
    assert!(!state.show_api);

    // Serde round-trip.
    let json = serde_json::to_string(&state).unwrap();
    let back: ScriptEditorViewState = serde_json::from_str(&json).unwrap();
    assert_eq!(back, state);

    // ViewState carries the field and tolerates malformed payloads.
    let vs = ViewState {
        script_editor: Some(state.clone()),
        ..Default::default()
    };
    let vs_json = serde_json::to_string(&vs).unwrap();
    let vs_back: ViewState = serde_json::from_str(&vs_json).unwrap();
    assert_eq!(vs_back.script_editor, Some(state));

    // Malformed payload degrades to None, not an error.
    let bad = vs_json.replace("selected_diagnostic", "selected_diag_x");
    let vs_bad: ViewState = serde_json::from_str(&bad).unwrap();
    assert_eq!(vs_bad.script_editor, None);
}
