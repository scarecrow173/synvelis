# Verification — synvelis#97 render_policy VCS-02 compare coverage slice

Date: 2026-12-03. Slice: `Project::render_policy`（schema v15・opaque JSON）の
VCS-02 semantic diff compare coverage 実装 — `ProjectMetaAdapter` への
presence-aware opaque exact leaf 追加と `DIFF_POLICY_VERSION` 4→5。
Canonical 検証は `mise run` 経由。base: branch 分岐点 `d3d23477`、
最終検証前に `e7096a10`（#804 までの origin/main）を merge 取り込み済み
（lease 外との重なりなし・competition なし）。Cargo.lock Ruviform pin
`c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`（merge 後も変更不要・差分なし）。

## 計測環境

| 項目 | 値 |
| --- | --- |
| Synvelis SHA | `d3d23477` + 本 slice 差分 + merge `e7096a10`（ledger/impl-ir に同記録） |
| OS / FS | Windows 11 x64 / NTFS |
| Toolchain | rustc 1.99.1（`58cf8f9c3`・2026-10-13）、git 2.54.0.windows.1 |
| Project schema | v16（`SCHEMA_VERSION = 16`、`Project::render_policy` は v15 で永続化済み — synvelis#518） |
| Diff policy | `DIFF_POLICY_VERSION = 5`（本 slice で 4→5） |

## 実行結果（実測・最終 merged tree）

| コマンド | OS | exit code | 結果 |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Windows 11 | 1 | **Fail（環境問題）** — `cargo fmt --all` が workspace 全ファイルを単一 rustfmt コマンドラインへ連結し、Windows CreateProcess 上限 32767 文字を超え `os error 206` で起動停止。未変更ツリーでも再現する既知の環境/tooling 問題（merged PR #787 で同 failure が記録済み）。lease 外 `mise.toml` は非変更。Pass とは記録しない |
| `mise run check synvelis-project` | Windows 11 | 0 | Pass（`--locked --all-targets`） |
| `mise run lint synvelis-project` | Windows 11 | 0 | Pass（clippy `-D warnings`）。初回 run は本 slice 新規 test header の doc-markdown 指摘（自分のスコープ内）で exit 101 — 修正後の再 run で exit 0 |
| `mise run test synvelis-project` | Windows 11 | 0 | Pass — 全 suite 緑。`vcs02_render_policy_diff.rs` 6 tests・`vcs06_render_policy_matrix.rs` 4 tests を含み既存 suite 非回帰 |
| `mise run test-rt` | Windows 11 | 0 | Pass |
| `mise run build synvelis-project` | Windows 11 | 0 | Pass |

## 補助証拠（canonical = mise）

- `cargo fmt -p synvelis-project -- --check` — clean（diff 0。
  fmt-check 環境 failure に対する package 単位の代替観測。
  新規 test file は rustfmt 適用済み）。
- `cargo test -p synvelis-project --test vcs02_render_policy_diff`
  — 6 passed（targeted run）。
- `cargo test -p synvelis-project --test vcs06_render_policy_matrix`
  — 4 passed（targeted run）。
- doc_status lint（`doc_status.js lint --json`）— 本 slice 新規 docs の
  blocking findings は 14 件。内訳: index 系 9 件（index-missing-entry
  3・orphan-index 3・orphan-navigation 3 — docs index は Coordinator
  が統合時に整備するため契約どおり許容）、tracked-legacy-doc 3・
  tracked-execution-doc 2（Coordinator 指定の legacy chain 形式に固有。
  merged 済み vcs-06-render-policy-matrix slice と同一の 5 件・同じ
  systemic 分類）。legacy-relation-field・missing-lifecycle・
  traceability-missing-upstream は frontmatter 修正で解消済み。
  corpus baseline（本 slice 新規分を除く）は不変。

## NotRun

- `mise run test-msrv` — **NotRun**（POLICIES.md §5・ユーザー指定どおり
  Daily CI（daily-ci→ci.yml）へ委譲。必須検証に含めない）。
- `*-full` / Feature Matrix / 3OS 横断 / 実 GUI・実 OS・実
  provider/remote・plugin host・RT render・consumer precision・
  CI gate — タスク指定により対象外（外部 gate・後続 slice）。
- `render_policy` の意味解釈・validation・render 実行 — opaque JSON
  のまま対象外。

## Case 判定（ledger 対応）

| Case | 判定 | 根拠 |
| --- | --- | --- |
| VCS-DIFF-12 render_policy | `Pass` | `render_policy_only_difference_is_typed_change`（vcs06）+ `render_policy_only_difference_is_deterministic_typed_change_ab_ba` 他 5 test（vcs02_render_policy_diff）— policy v5 で render-policy-only 差分が AB/BA 両方向・反復で deterministic な Project singleton `Modified`×1（`render_policy` 1 leaf・nested 内部 path 再帰なし・before/after `SemanticValueRef` digest 差あり）の `Different`/`Complete`・0 unresolved。encoding-level で `None`（absent）と `Some(Value::Null)` を区別（manual projection pin）。`1` vs `1.0`・nested scalar 差異も `Different`、同一値は `Equal`。pre-v15 absence は実 migration ladder（schema v14 envelope + `resolve_saved_head`）で true absence — absence 同士 `Equal`、presence とは typed change かつ `Complete`。Project domain exclusion で `Equal`。AA は同一 bytes fast path |
| VCS-RESTORE-11 render_policy | `Pass`（実測どおり・非回帰） | `restore_as_copy_preserves_render_policy_verbatim` — 前 slice の pin を変更なしで維持。HEAD→snapshot→envelope readback で `render_policy` の JSON 等価・serialized bytes 等価。headless lane のみの Pass であり real OS/plugin/consumer 受入を意味しない |
| VCS-APPLY-11 render_policy | `Unsupported` | `render_policy_field_evidence_is_fail_closed_unsupported` — policy v5 の real diff が emit する Project singleton `render_policy` change をそのまま `apply_selected` に渡し、既存 singleton field gate が mutation 前に `ApplyError::UnsupportedField { kind: Project, field: "render_policy" }` で拒否・live project/revision/history 不変・journal terminal `Failed`。prior slice の synthetic fixture は real emitted change に置き換え済み。render-policy apply capability は実装されていない |

## 正直な境界記録（persistence boundary）

`Some(Value::Null)` は serde の `Option<Value>` 挙動により
`"render_policy":null` へ serialize され、re-parse で `None` へ
collapse する（最小 repro で実測確認）。`capture_project`/
`resolve_saved` は必ず canonical bytes を re-parse するため、現行
schema の real pipeline では projection に `Some(Value::Null)` は
到達しえない。diff engine の encoding-level presence 契約
（`None`=`"absent"` vs `Some(Null)`=`"present:null"` の区別）は
manual projection pin で検証済みだが、end-to-end では null-present
bytes と absent bytes が projection-level `Equal` に収束する。
これは diff gap ではなく storage 表現の性質であり、`project.rs`
serde 契約の変更は本 slice の editable scope 外。
`render_policy_some_null_collapses_at_persistence_boundary` が
この挙動を test として pin している。

## merge compensation の参照 evidence

`merge/engine.rs` の downstream guard
`render-policy-not-in-vcs02-projection`（`PartialProjection`
fail-closed）は本 slice では変更していない。compare coverage が
閉じたため guard の発火条件は変わるが、guard の整理は merge
engine 側の残件（非目標）。
