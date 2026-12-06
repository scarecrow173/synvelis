# TIM-04 undo/history plugin-state semantics evidence (synvelis#128 slice C design)

## 対象

- base / validation baseline: `05713cc45e6cf1afe1a2f3d25bb9eb94684fbc0c`（作業開始時に fetch した `origin/main` と同一）
- 検証 tree: 上記 base に `docs/designs/tim04-undo-history-plugin-state.md` と本 evidence 2 ファイルを加えた design-only working tree。実装コードと `Cargo.lock` の差分はない
- OS/Arch: Windows x86_64 (`MINGW64_NT-10.0-26300`)
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- ruviform resolved rev: `437aaa8ab81a23c92915573dcd56c50fbb817899`（`Cargo.lock` 正本、pin 変更なし）
- branch: `feature/128-tim04-undo-state-design`
- 最終検証前の `git fetch origin main` で `origin/main` は同一 SHA `05713cc45e6cf1afe1a2f3d25bb9eb94684fbc0c` のままだった。merge/rebase による tree 変化はなく、直前の canonical lane 結果を同一 base の検証として記録する

machine-readable 行は `tim04_undo_history_plugin_state.jsonl` を参照する。JSONL には case、command、exit code、verdict、environment、artifact/path、InfrastructureFailure の分類を記録する。

## スコープ宣言

本 slice は undo/redo/history navigation と VCS/merge/copy 系 project content restoration における plugin-state semantics の設計だけを主張する。production undo/history implementation、restore-at-attach、boot attach-time restore、project open/new 後の engine re-attach、VCS/copy restore execution、wire/API、UX surface、real ABI/offline render/EXT-L3 evidence、Issue #128 全体の close は主張しない。

設計 slice の Pass は、設計文書が起稿されたこと、参照した既存契約が現行 main で確認されたこと、指定 baseline canonical lane を実行したこと、prek hygiene を実行したこと、結果が evidence に記録されたことである。runtime state restore の製品受入 Pass ではない。

## 参照した既存契約

| 根拠 | 確認した事実 | 設計への反映 |
| --- | --- | --- |
| `docs/designs/tim04-save-path-wiring.md` / PR #883 | recreated instance へ保存済み state を暗黙に再適用しない。証明がない限り state loss を隠して `Restored` と表示しない | conditional re-apply を implicit default ではなく explicit admission result として設計した |
| 同じく save-path wiring | save ordering、HEAD/blob readback reconcile、crash/atomicity、typed receipt、honest loss surfacing が固定済み | content restored、instance recreated、state re-applied、RT active を別 fact に分離した |
| `crates/synvelis-project/src/controller.rs` | undo/redo は project content snapshot を戻すが live revision は前進し、runtime plugin state を扱わない | undo 後 revision を capture revision と直接比較しない。history provenance metadata を後続実装前提にした |
| `crates/synvelis-workspace/src/session.rs` | undo/redo 成功時に committed revision を engine へ通知する | project content restoration と runtime recreation の保証を分けた |
| `crates/synvelis-app/src/composition.rs` | `restore_plugin_state_quiesced` seam は存在するが production undo path へ未接続 | quiescence/atomicity を必要証拠とし、production 接続は後続 slice に分離した |
| `crates/synvelis-project/src/plugin_state.rs` | Strict restore admission は quality/coverage/duplicate/count/stable identity/blob integrity を preflight で検査する | Strict/Standard の fail-closed/conditional continuation 境界に利用した |
| `docs/designs/tim-04-vcs-history-manifest-correlation.md` | VCS bytes から saved HEAD 名を導けず、head-insensitive matching。schema v1 に同一 revision 内 ordering key がなく複数一致は fail-closed | undo/history で ordering ambiguity を隠さず、schema migration を compatibility-implementation follow-up として分離した |

## 設計判断

| 論点 | 設計上の判断 | 状態 |
| --- | --- | --- |
| 基本方式 | 選択肢 A（常に re-apply しない）、B（admission 付き conditional re-apply）、C（undo 全体 rollback）、D（schema migration 先行）を比較し、B を採用案とした | ユーザー決裁済み。design status は approved |
| undo atomicity | project content undo は成功し、runtime state loss は typed receipt で分離する案を採用 | ユーザー決裁済み |
| undo/history correlation | 現行 undo stack は revision/head provenance を持たないため、現行 data model のままでは re-apply 不許可。session/history metadata による一意な correlation を後続実装条件にした | 設計判断 |
| VCS/copy correlation | 既存 head-insensitive matching と verbatim copy を維持し、copy 成功を runtime state restored と混同しない | 既存契約と一致 |
| schema v1 ordering | ordering key 不在による複数一致は fail-closed ambiguity。migration は compatibility-implementation follow-up として別 slice で扱う | 採用方向は決定済み。migration 本体は未実装 |
| external dependency | Strict では pinned/self-contained evidence を要求し、Standard では conditional continuation を許可するが exact を主張しない。contract evolution は restoration-contract follow-up が所有する | 採用方向は決定済み。contract design/evolution 本体は未実装 |

## ユーザー決裁反映

初回 evidence 作成後に受け取ったユーザー決裁を design document へ反映し、本 evidence の判断表を同期した。Option B（admission-based conditional re-apply）は採用済み、design status は approved、external dependency evidence requirement は restoration-contract follow-up concern、schema v1 ordering migration は compatibility-implementation follow-up concern として分離する。今回の更新は docs-only であり、コード/baseline test 対象 tree を変えないため、canonical lane は初回結果を同一 base の記録として保持し、docs-level hygiene のみ再実行した。

## Canonical lanes (mise)

| lane | exit | verdict | 補足 |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure | `cargo fmt --all -- --check` 起動時に Windows `os error 206`（ファイル名または拡張子が長すぎます）。rustfmt violation ではなく、Pass に読み替えない |
| `mise run test synvelis-project --test plugin_state` | 0 | Pass | 36 passed / 0 failed。設計が引用する既存 restore admission/quality oracle の baseline 確認。実装変更の検証ではない |

`*-full`、Feature Matrix、MSRV、3OS 横断、GUI/EXT-L3、実装 lane は本 slice の必須検証に含めない。

## hygiene / auxiliary evidence

| lane | exit | verdict | 補足 |
| --- | ---: | --- | --- |
| `mise exec -- prek run --files docs/designs/tim04-undo-history-plugin-state.md evidence/sv128/tim04-undo-history-plugin-state.md evidence/sv128/tim04_undo_history_plugin_state.jsonl` | 0 | Pass | trailing whitespace/end-of-file/mixed line ending/BOM/private-key 検査が Pass。prek hygiene は mise task ではないため補助証拠 |

## 検証結果の意味

- Runtime Verification: NotApplicable。production undo/history/copy runtime implementation を追加していない。
- Formal Verification: NotApplicable。Kani/TLA+/model checking は追加していない。
- baseline oracle: `plugin_state` test 36/36 Pass は既存 restore admission/quality/readback semantics の非退行確認であり、undo/history re-apply が実装済みである証拠ではない。
- InfrastructureFailure: canonical `fmt-check` は環境の long path 失敗で未成立。文書のみの変更であり rustfmt 対象コード差分はないが、この事実を Pass に読み替えない。

## 主張しない範囲

- Undo/History/Copy Restore production implementation が存在すること。
- recreated runtime instance へ state が実際に re-apply できること。
- Strict/Standard policy の wire/API/UX surface が実装済みであること。
- schema v1 ordering migration の migration design/implementation 本体。採用方向の記録は主張するが、migration 本体は主張しない。
- real ABI VST3/CLAP、offline render、AudioLens cross-gate、Windows Virtual-first 製品受入、最終 3OS acceptance。
- docs index の同期。docs index は Coordinator が統合時に整備する。
