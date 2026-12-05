# TIM-04 save-path wiring evidence (synvelis#128 slice A)

## 対象

- base: `9bdaa089` (dispatch 時点の最新 origin/main 取込み後)
- head (検証対象 code/test/docs tree): `6833f47f370b4a5138d271d1742a476b3cae971f` — 本 evidence の更新 commit は evidence/docs-only の差分であり、検証対象 tree を変えない。最終 branch head SHA は PR 本文に明示する
- OS/Arch: Windows x86_64
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- ruviform resolved rev: `543dced7` (`Cargo.lock` 正本、pin 変更なし)
- worktree: `G:/orca/workspaces/synvelis/sv128-save-wiring` (fmt-check のみ verification-only mirror `C:/sv128m`)

machine-readable 行は `tim04_save_path_wiring.jsonl` を参照 (各行の environment にも head_sha を記録)。

## Branch CI

`gh api repos/scarecrow173/synvelis/commits/<head>/check-runs` は total_count=0、`gh pr checks` も "no checks reported" — **branch CI run/check は対象 head に存在しない。Pass とは読み替えない**。CI は Daily 集約であり、merge 後の main SHA に対する統合検証は Daily CI が担う (worker の完了ゲートではない契約)。

## スコープ宣言

本 slice は production `syn.project.save` の plugin-state wiring のみを主張する。Reload/Offline/Crash、Undo/History production implementation、real ABI VST3/CLAP artifact lane、real-machine/3OS/GUI/EXT-L3、Issue #128 全体の close は主張しない。headless production-path Pass と製品最終ゲートは区別する。

## Canonical lanes (mise)

| lane | verdict | 補足 |
| --- | --- | --- |
| `mise run fmt-check` | Pass (mirror) | dispatch worktree では `os error 206` (Windows long path)。pre-approved verification-only short-path mirror `C:/sv128m` に同一 base + 本 diff を git worktree で再現し実行。mirror は commit 対象外。os error 206 を Pass と読み替えていない |
| `mise run check synvelis-project` | Pass | exit 0 |
| `mise run lint synvelis-project` | Pass | exit 0 |
| `mise run test synvelis-project --test plugin_state` | Pass | exit 0。Strict quality gate / readback reconcile の authoritative test 非退行 |
| `mise run test synvelis-project` | Pass | exit 0 |
| `mise run test-project-real-fs` | Pass | exit 0。project filesystem/publish atomicity 非退行 |
| `mise run check synvelis-app` | Pass | exit 0 |
| `mise run lint synvelis-app` | Pass | 初回 exit 101 (clippy assert-is-empty 1件、実装欠陥ではなく test 表記) を修正し再実行で exit 0 |
| `mise run test synvelis-app --test tim04_save_path_wiring` | Pass | 9/9 pass (needs-fix 対応で digest-level oracle 強化 + generation_inactive/unresolved case 追加後の再実行) |
| `mise run test synvelis-app` | Pass | exit 0。既存 JSON 契約・plugin dock/library jobs sidecar 非退行 |
| `mise run test-rt` | Pass | exit 0。RT callback への filesystem IO/capture 非侵入 |
| `mise run check-headless-deps` | Pass | exit 0。headless dependency 境界非退行 (gpui/OS 依存なし) |
| `mise run check-ruviform-rev` | Pass | exit 0。lock/vendor/rev drift なし。pin 変更なし |

artifact-dependent real ABI lane (`-- --ignored`) は本 slice で case を追加しなかったため NotRun。`cargo` 直接実行は行っていない (全て canonical = mise)。

### 直接観測と未観測の区別 (needs-fix 対応で明示)

- 直接観測: capture/correlation/digest-level readback (receipt `manifest_digest` == sha256(readback manifest bytes)、blob readback digest == record digest)、not_captured の3 typed reason (`composition_unavailable`/`generation_inactive`/`processors_empty`)、stateless unsupported、unresolved binding が exact/captured にならないこと、CAS conflict negative oracle、repeated save correlation、receipt surface。
- 未観測 (残件): plugin-state publish/readback failure を production path で直接観測する fault-injection 手段は lease 内にない。indeterminate/readback reconcile の authoritative semantics は `synvelis-project` 既存 `plugin_state` test (fault-injected store) が担保し、本 slice はその意味論を変更していない。endpoint/project mismatch coverage issue は typed evidence として実装済みだが production-path 構成 test は残件。

## pstack Verification

- Runtime Verification: **Pass**。`crates/synvelis-app/tests/tim04_save_path_wiring.rs` の 9 case が production save path (`compose_routing_engine` + `SynvelisApp::project_save`) の実行証拠。positive oracle (capture/correlation/readback) と negative oracle (CAS conflict で false manifest なし、not_captured honest receipt) を含む。
- Formal Verification: **NotApplicable**。Kani/TLA+/model checking は追加していない。ordering/publish atomicity の authoritative 検証は `PluginStateSession`・store publish・HEAD CAS の既存型付き契約と既存 test (`test-project-real-fs`、`plugin_state`) が担い、本 slice はそれらの意味論を変更していないため。
- pstack session subagent review: **NotRun**。single-worker dispatch で sub-dispatch 禁止、かつ session 圧縮が進行したため review subagent を起動しなかった。代わりに negative oracle を production test に組み込んだ。

## 判断・残件

- **bundle layout owner**: `DirectoryBundleStore::plugin_state_store` が `<bundle>/plugin-state` を所有し、app は path を組み立てない。
- **capture/save ordering**: project snapshot・両 sidecar・project file の着陸後にのみ capture/publish。plugin-state 失敗は project save を undo せず typed receipt で分離。orphan blob は HEAD/manifest 成功証拠ではない。
- **undo/history**: recreated instance への暗黙 re-apply を行わない honest loss surfacing を設計判断として固定 (docs/designs 参照)。implementation は後続 slice。
- **Strict opt-in**: production wire は parameterless で `service.rs`/`binding.rs` が lease 外のため公開せず。production save は `Standard` で動作し、`Strict` fail-closed semantics は `synvelis-project` 既存 test が authoritative evidence。wire exposure は残件。
- **VCS interaction**: VCS backend は `main.json` を対象とし `plugin-state/` tree を commit identity に合成しない。copy restore は既存 verbatim copy contract を使う。同一 revision/head の distinct 複数 manifest は schema v1 に ordering key がなく copy restore で ambiguous failure になり得る制限を docs に記録。
- **既知 deferred gap**: `project_open_inner` の engine detached forever は本 slice で直さない。restore は実装しない。
- docs index は Coordinator が統合時に整備する (本 slice では未同期のまま)。
