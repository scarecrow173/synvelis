use std::cell::OnceCell;
use std::collections::BTreeMap;

use ruviform_script::{self as rf, ScriptAnalyzer as _};
use ruviform_script_luau::{LuauAnalyzer as ProductAnalyzer, LuauAnalyzerOptions};
use synvelis_script::{
    AnalyzeRequest, AnalyzeResult, AnalyzerCapabilities, AnalyzerDescriptor, AnalyzerError,
    Completion, CompletionKind, Diagnostic, DiagnosticKind, DiagnosticLevel, DiagnosticSeverity,
    ScriptAnalyzer, ScriptBackendVersion, ScriptLanguageId, SourcePosition, SourceRange,
    SourceRevision, TypeDefinition,
};

const MIRROR_CONTRACT_VERSION: u32 = 1;
const RF_CONTRACT_VERSION: u32 = 1;
const RF_SOURCE_SCHEMA_VERSION: u32 = 1;
const RF_DEFINITION_SCHEMA_VERSION: u32 = 1;
const LUAU_DEFINITION_REVISION: rf::SourceRevision = rf::SourceRevision::new(1);

type DefinitionSnapshot = BTreeMap<String, String>;

/// Ruviform の Luau.Analysis を Synvelis の解析ポートに接続する。
///
/// 接続したスレッドでのみ使用できる。型定義の集合を変更する場合は
/// 新しいインスタンスを作成する。
pub struct LuauAnalyzer {
    product: ProductAnalyzer,
    descriptor: AnalyzerDescriptor,
    definitions: OnceCell<Result<DefinitionSnapshot, AnalyzerError>>,
}

impl LuauAnalyzer {
    /// native analyzer を接続する。補完が必要な consumer のみ有効化する。
    ///
    /// # Errors
    /// ABI や契約の不一致、または native analyzer の初期化失敗を返す。
    pub fn connect(enable_completion: bool) -> Result<Self, AnalyzerError> {
        check_version(
            "rf.contract_version",
            RF_CONTRACT_VERSION,
            rf::CONTRACT_VERSION,
        )?;
        check_version(
            "rf.source_schema_version",
            RF_SOURCE_SCHEMA_VERSION,
            rf::SOURCE_SCHEMA_VERSION,
        )?;
        check_version(
            "rf.type_definition_schema_version",
            RF_DEFINITION_SCHEMA_VERSION,
            rf::TYPE_DEFINITION_SCHEMA_VERSION,
        )?;
        let product = ProductAnalyzer::connect(&LuauAnalyzerOptions {
            enable_completion,
            ..LuauAnalyzerOptions::default()
        })
        .map_err(map_error)?;
        let d = product.descriptor();
        check_version(
            "rf.analyzer.contract_version",
            RF_CONTRACT_VERSION,
            d.version.contract_version,
        )?;
        let descriptor = AnalyzerDescriptor {
            analyzer_id: d.analyzer_id.as_str().to_owned(),
            language: ScriptLanguageId(d.language.as_str().to_owned()),
            version: ScriptBackendVersion {
                impl_version: format!(
                    "synvelis-adapter/{};{}",
                    env!("CARGO_PKG_VERSION"),
                    d.version.impl_version
                ),
                contract_version: MIRROR_CONTRACT_VERSION,
            },
            capabilities: AnalyzerCapabilities {
                diagnostics: match d.capabilities.diagnostics {
                    rf::DiagnosticLevel::Unsupported => DiagnosticLevel::Unsupported,
                    rf::DiagnosticLevel::Syntax => DiagnosticLevel::Syntax,
                    rf::DiagnosticLevel::SyntaxAndType => DiagnosticLevel::SyntaxAndType,
                    _ => return Err(internal("unknown native diagnostic capability")),
                },
                completion: d.capabilities.completion,
                max_source_bytes: d.capabilities.max_source_bytes.unwrap_or(0),
                supported_languages: d
                    .capabilities
                    .supported_languages
                    .iter()
                    .map(|id| ScriptLanguageId(id.as_str().to_owned()))
                    .collect(),
            },
        };
        Ok(Self {
            product,
            descriptor,
            definitions: OnceCell::new(),
        })
    }

    fn load_definitions(
        &self,
        definitions: &[TypeDefinition],
        language: &rf::ScriptLanguageId,
    ) -> Result<(), AnalyzerError> {
        let mut requested = BTreeMap::new();
        for def in definitions {
            if def.package_name.is_empty() || def.package_name.contains('\0') {
                return Err(invalid("invalid type definition package name"));
            }
            if requested
                .insert(def.package_name.as_str(), def.source.as_str())
                .is_some()
            {
                return Err(invalid("duplicate type definition package name"));
            }
        }
        // ロードの途中で失敗しても unload できないため、失敗も保持する。
        let loaded = self.definitions.get_or_init(|| {
            for (&package, &source) in &requested {
                self.product
                    .add_type_definition(&rf::TypeDefinition::new(
                        package,
                        rf::ScriptSource::new(
                            source,
                            language.clone(),
                            None,
                            LUAU_DEFINITION_REVISION,
                        ),
                    ))
                    .map_err(map_error)?;
            }
            Ok(requested
                .iter()
                .map(|(&k, &v)| (k.to_owned(), v.to_owned()))
                .collect())
        });
        let loaded = loaded.as_ref().map_err(Clone::clone)?;
        if !loaded
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .eq(requested)
        {
            return Err(invalid(
                "type definition snapshot changed; reconnect the analyzer",
            ));
        }
        Ok(())
    }
}

impl ScriptAnalyzer for LuauAnalyzer {
    fn descriptor(&self) -> &AnalyzerDescriptor {
        &self.descriptor
    }

    fn analyze(&self, request: &AnalyzeRequest) -> Result<AnalyzeResult, AnalyzerError> {
        if request.language != request.source.language
            || request.language != self.descriptor.language
        {
            return Err(invalid(
                "source and request languages must match the analyzer language",
            ));
        }
        let diagnostics = match request.wanted.diagnostics {
            None | Some(DiagnosticLevel::Unsupported) => rf::DiagnosticLevel::Unsupported,
            Some(DiagnosticLevel::Syntax) => rf::DiagnosticLevel::Syntax,
            Some(DiagnosticLevel::SyntaxAndType) => rf::DiagnosticLevel::SyntaxAndType,
            Some(_) => return Err(invalid("unknown requested diagnostic capability")),
        };
        let completion = request.wanted.completion;
        let wanted = rf::WantedCapabilities {
            diagnostics,
            completion,
        };
        if let Some(capability) = wanted
            .capability_ids()
            .difference(&self.product.descriptor().capabilities.capability_ids())
            .next()
        {
            return Err(AnalyzerError::Unsupported {
                capability: capability.to_string(),
            });
        }
        let cursor = request
            .cursor
            .map(|cursor| position_at(&request.source.text, cursor.byte_offset))
            .transpose()?;
        if completion && cursor.is_none() {
            return Err(invalid("completion requested without cursor position"));
        }

        let language = rf::ScriptLanguageId::new(request.language.0.as_str());
        self.load_definitions(&request.type_definitions, &language)?;
        let native_request = rf::AnalyzeRequest {
            source: rf::ScriptSource::new(
                request.source.text.as_str(),
                language.clone(),
                None,
                rf::SourceRevision::new(request.source.revision.0),
            ),
            language,
            type_definitions: None,
            wanted,
            cursor,
        };
        convert_result(
            self.product.analyze(&native_request).map_err(map_error)?,
            completion,
        )
    }
}

fn check_version(field: &str, expected: u32, actual: u32) -> Result<(), AnalyzerError> {
    if expected == actual {
        Ok(())
    } else {
        Err(AnalyzerError::VersionMismatch {
            field: field.to_owned(),
            expected: expected.to_string(),
            actual: actual.to_string(),
        })
    }
}

fn position_at(source: &str, offset: usize) -> Result<rf::SourcePosition, AnalyzerError> {
    let prefix = source
        .get(..offset)
        .ok_or_else(|| invalid("cursor offset out of range or not on char boundary"))?;
    let line = u32::try_from(prefix.bytes().filter(|&b| b == b'\n').count())
        .map_err(|_| invalid("cursor line overflow"))?;
    let line_prefix = prefix.rsplit('\n').next().unwrap_or(prefix);
    let col = u32::try_from(line_prefix.len()).map_err(|_| invalid("cursor column overflow"))?;
    let offset = u64::try_from(offset).map_err(|_| invalid("cursor offset overflow"))?;
    Ok(rf::SourcePosition { offset, line, col })
}

fn convert_result(
    result: rf::AnalyzeResult,
    completion: bool,
) -> Result<AnalyzeResult, AnalyzerError> {
    let source_revision = SourceRevision(result.source_revision.get());
    let diagnostics = result
        .diagnostics
        .into_iter()
        .map(|d| convert_diagnostic(d, source_revision))
        .collect::<Result<_, _>>()?;
    if !completion && !result.completions.is_empty() {
        return Err(internal("native analyzer returned unrequested completions"));
    }
    let completions = completion
        .then(|| {
            result
                .completions
                .into_iter()
                .map(|c| convert_completion(c, source_revision))
                .collect::<Result<_, _>>()
        })
        .transpose()?;
    Ok(AnalyzeResult {
        diagnostics,
        completions,
        source_revision,
    })
}

fn convert_diagnostic(
    d: rf::Diagnostic,
    source_revision: SourceRevision,
) -> Result<Diagnostic, AnalyzerError> {
    let code = d
        .code
        .filter(|code| !code.is_empty())
        .ok_or_else(|| internal("native diagnostic is missing its code"))?;
    // Luau 0.740 の TypeError::code() は 1000 + TypeErrorData の index。
    // SyntaxError (1014) は shim が parse として別扱いする。
    let kind = match code.as_str() {
        "parse" => DiagnosticKind::Syntax,
        numeric if matches!(numeric.parse::<u32>(), Ok(1000..=1013 | 1015..=1066)) => {
            DiagnosticKind::Type
        }
        _ => DiagnosticKind::Other,
    };
    let severity = match d.severity {
        rf::DiagnosticSeverity::Error => DiagnosticSeverity::Error,
        rf::DiagnosticSeverity::Warning => DiagnosticSeverity::Warning,
        rf::DiagnosticSeverity::Info => DiagnosticSeverity::Information,
        _ => return Err(internal("unrepresentable native diagnostic severity")),
    };
    Ok(Diagnostic {
        code,
        kind,
        severity,
        message: d.message,
        range: convert_range(d.range, "diagnostic range")?,
        source_revision,
    })
}

fn convert_completion(
    c: rf::Completion,
    source_revision: SourceRevision,
) -> Result<Completion, AnalyzerError> {
    // Text は固定した shim で binding の写像先。それ以外の縮退は復元しない。
    let kind = match c.kind {
        rf::CompletionKind::Field => CompletionKind::Property,
        rf::CompletionKind::Text => CompletionKind::Binding,
        rf::CompletionKind::Keyword => CompletionKind::Keyword,
        _ => CompletionKind::Other,
    };
    Ok(Completion {
        kind,
        label: c.label,
        detail: c.detail,
        insert_text: c.insert_text,
        replace_range: convert_range(c.replace_range, "completion replacement range")?,
        source_revision,
    })
}

fn convert_range(
    range: Option<rf::SourceRange>,
    field: &str,
) -> Result<SourceRange, AnalyzerError> {
    let range = range.ok_or_else(|| internal(format!("native result is missing its {field}")))?;
    if (range.start.line, range.start.col) > (range.end.line, range.end.col) {
        return Err(internal(format!("native result has a reversed {field}")));
    }
    let convert = |p: rf::SourcePosition| SourcePosition {
        line: p.line,
        column: p.col,
    };
    Ok(SourceRange {
        start: convert(range.start),
        end: convert(range.end),
    })
}

fn map_error(error: rf::AnalyzerError) -> AnalyzerError {
    match error {
        rf::AnalyzerError::Unavailable { .. } => AnalyzerError::Unavailable,
        rf::AnalyzerError::Unsupported { capability } => AnalyzerError::Unsupported {
            capability: capability.to_string(),
        },
        rf::AnalyzerError::StaleResult => AnalyzerError::StaleResult,
        rf::AnalyzerError::InvalidRequest { reason } => AnalyzerError::InvalidRequest { reason },
        rf::AnalyzerError::VersionMismatch {
            field,
            expected,
            actual,
        } => AnalyzerError::VersionMismatch {
            field,
            expected,
            actual,
        },
        rf::AnalyzerError::Internal { message } => AnalyzerError::Internal { message },
        _ => internal(format!("unknown native analyzer error: {error}")),
    }
}

fn invalid(reason: impl Into<String>) -> AnalyzerError {
    AnalyzerError::InvalidRequest {
        reason: reason.into(),
    }
}

fn internal(message: impl Into<String>) -> AnalyzerError {
    AnalyzerError::Internal {
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AnalyzerError, DiagnosticKind, SourceRevision, check_version, convert_diagnostic, rf,
    };

    #[test]
    fn diagnostic_conversion_does_not_invent_code_range_or_kind() {
        let revision = SourceRevision(2);
        let diagnostic = |code: Option<&str>, range| rf::Diagnostic {
            severity: rf::DiagnosticSeverity::Error,
            message: "diagnostic".to_owned(),
            code: code.map(str::to_owned),
            range,
        };
        let range = Some(rf::SourceRange::default());
        for entry in [diagnostic(None, range), diagnostic(Some("parse"), None)] {
            assert!(matches!(
                convert_diagnostic(entry, revision),
                Err(AnalyzerError::Internal { .. })
            ));
        }
        for code in ["lint", "9000", "1014"] {
            let unknown = convert_diagnostic(diagnostic(Some(code), range), revision).unwrap();
            assert_eq!(unknown.kind, DiagnosticKind::Other);
            assert_eq!(unknown.code, code);
        }
    }

    #[test]
    fn upstream_version_drift_is_typed() {
        assert_eq!(
            check_version("rf.contract_version", 1, 2),
            Err(AnalyzerError::VersionMismatch {
                field: "rf.contract_version".to_owned(),
                expected: "1".to_owned(),
                actual: "2".to_owned(),
            })
        );
    }
}
