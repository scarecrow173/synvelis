# sv#176 S6 evidence: 明示 artifact path real plugin registry

## 対象 SHA / 環境

- base SHA / 開始時 `origin/main`: `a21262b6fda78743183bd023af4dfb64b588eed2`
- ruviform resolved SHA (`Cargo.lock`): `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- OS: Windows 11 x86_64（MSYS2 シェル上のローカル検証）
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- branch head SHA: PR 本文に記録する（この evidence file を含む commit SHA は自己参照できないため、evidence 内での確定値固定は不可能）
- branch CI Run URL / 状態: push 後に確認する。なお `ci.yml` は `workflow_dispatch` 専用で branch push trigger がなく、手動 dispatch も本 slice では禁止

## 実装判断

- production registry の入力は呼び出し側が与えた explicit artifact path のみとした。system-wide scanner、既定ディレクトリ走査、cache、browser、trust policy、target/fixture の暗黙探索は production に入れていない。
- `synvelis-native` の process boundary は既存の `SYNVELIS_PROJECT_DIR` と同じ最小経路である環境変数 `SYNVELIS_PLUGIN_ARTIFACTS` を使う。文法は `vst3=PATH|clap=PATH`。未設定/空は従来どおり空 registry、1件でも不正なら起動を exit code 3 で拒否する。project dir の有無より先に spec を検証し、Unicode として解釈できない値は lossy conversion せず `InvalidSpecEncoding` で拒否する。
- descriptor scan、ABI bridge、artifact hash は upstream `Vst3Library` / `ClapLibrary` host bridge に委譲し、Synvelis 側で再実装しない。upstream が返す descriptor identity/version、adapter revision、artifact identity を記録し、返さない値は捏造しない。
- upstream factory は load 元 library を shared ownership で保持する。registry は factory を `PluginHostProcessors` 経由で composition-owned `PluginHost` へ move し、並行する別 host/resolver/second source of truth は作らない。
- 現行 upstream pin では VST3/CLAP in-process factory に `create_sendable()` がない。production L0 registration は descriptor/provenance と host scan の接続を提供するが、real ABI endpoint が必要な routing activation は upstream の typed refusal に fail-closed し得る。本 slice は production generic L1 runner を提供しない。
- same-instance probe では registry が scan した descriptor を使い、test-only runner を持つ L1 route を composition-owned host へ登録する。これは `StablePluginInstanceId` → same host endpoint → editor session open attempt の配線証拠であり、Native Dock Pass や production runner 提供の証拠ではない。

## artifact identity

| artifact | SHA-256 | bytes |
| --- | --- | ---: |
| `target/debug/ruviform_plugin_test_vst3.dll` | `d5dd7ada0f2b0e646b204ad68fd2f2c6b7db7bc87ea8f6dddf9ae714c37b9916` | 757248 |
| `target/debug/ruviform_plugin_test_clap.dll` | `880783e536588df74954e87ff78af09acf2b6046fb438df6faffca9966cdfcb2` | 1220608 |
| `target/debug/synvelis-plugin-test-vst3-l1-runner.exe`（test-only） | `6a11a4ea80b6c4b20b3b6d018ee3d45e2d94d99b55a0aaceaea9058402f511e4` | 1598976 |
| `target/debug/synvelis-plugin-test-clap-l1-runner.exe`（test-only） | `e1f6bb982d12d24d5064f23f20fbd38b9114e238ca1b0cd25c1b5c6ba8a3fa0c` | 1615360 |

adapter revision は 4 leg とも `0.1.0`、descriptor version は `0.0.0`、vendor は `Ruviform Test` だった。観測された descriptor id の例: `org.ruviform-test.clap-test-editor`、`org.ruviform-test.clap-test-gain`、`624c8a3f1e9d057ba6f348d9c2e75b81`、`218a4f6d7c3b059ef1a24c68b9d37e51`。

## ローカル検証（変更範囲の検証）

canonical lane は `mise run`、直接 `cargo`/`rustfmt` は補助証拠である。結果の確定値は lane 完了後に更新する。

| 分類 | コマンド | 結果 | 補足 |
| --- | --- | --- | --- |
| canonical | `mise run fmt-check` | **Fail（環境/ tooling）** | Windows で `cargo fmt --all` が `ファイル名または拡張子が長すぎます。 (os error 206)` を返す。変更前 HEAD を `git archive` した一時 copy でも同じ exit 1 を再現したため、この差分起因ではない。`mise.toml` 変更は lease 外なので回避修正していない。 |
| 補助 | `cargo fmt -p synvelis-app -- --check` | **Pass, exit 0** | package-scoped formatting。canonical `cargo fmt --all` の代替受入ではない。 |
| 補助 | scoped `rustfmt --edition 2024 --check`（変更 Rust files） | **Pass, exit 0** | 変更ファイルの format 確認。 |
| canonical | `mise run check synvelis-app` | **Pass, exit 0** | lane log: `lane-logs/check_synvelis-app.log` |
| canonical | `mise run lint synvelis-app` | **Pass, exit 0** | lane log: `lane-logs/lint_synvelis-app.log` |
| canonical | `mise run test synvelis-app` | **Pass, exit 0** | registry tests 8/8、plugin_dock_probe 12/12 を含む。lane log: `lane-logs/test_synvelis-app.log` |
| canonical | `mise run check-app-native` | **Pass, exit 0** | lane log: `lane-logs/check-app-native.log` |
| canonical | `mise run lint-app-native` | **Pass, exit 0** | lane log: `lane-logs/lint-app-native.log` |
| canonical | `mise run build-app-native` | **Pass, exit 0** | build/link 証拠であり実窓実行証拠ではない。lane log: `lane-logs/build-app-native.log` |
| canonical | `mise run check-app-gpui` | **Pass, exit 0** | lane log: `lane-logs/check-app-gpui.log` |
| canonical | `mise run lint-app-gpui` | **Pass, exit 0** | lane log: `lane-logs/lint-app-gpui.log` |
| canonical | `mise run test-app-gpui` | **Pass, exit 0** | lane log: `lane-logs/test-app-gpui.log` |
| canonical | `mise run check-app-uitest` | **Pass, exit 0** | lane log: `lane-logs/check-app-uitest.log` |
| canonical | `mise run lint-app-uitest` | **Pass, exit 0** | lane log: `lane-logs/lint-app-uitest.log` |
| canonical | `mise run test-app-uitest` | **Pass, exit 0** | lane log: `lane-logs/test-app-uitest.log` |
| canonical | `mise run check-headless-deps` | **Pass, exit 0** | lane log: `lane-logs/check-headless-deps.log` |

## `fmt-check` の環境失敗切り分け

canonical command `mise run fmt-check` は Windows ローカルで exit 1 だった。直接原因は `cargo fmt --all -- --check` の起動時エラー `ファイル名または拡張子が長すぎます。 (os error 206)` であり、rustfmt が差分を報告する前に停止する。切り分けとして、未変更 HEAD `a21262b6fda78743183bd023af4dfb64b588eed2` を `git archive HEAD` で一時 directory へ展開し、mise trust 影響を除くため copy 内の `mise.toml` / `mise.ci.toml` を除いて同じ `cargo fmt --all -- --check` を実行したところ、同じ `os error 206` で exit 1 を再現した。したがってこれは本差分の formatting 失敗ではなく、Windows 上の workspace-wide `cargo fmt --all` 起動問題と判断する。`mise.toml` / workflow / root manifest は lease 外なので変更していない。

## deterministic registry tests

`mise run test synvelis-app`（canonical, exit 0）内で `tests/plugin_registry.rs` は 8/8 Pass だった。対象は explicit spec parse、unsupported format、missing artifact、invalid binary load、duplicate plugin id、VST3/CLAP descriptor/provenance、scanned factory の composition host 型への登録である。

## production same-instance probe

`mise run test synvelis-app`（canonical, exit 0）内で `tests/plugin_dock_probe.rs` の次の 4 leg が Pass した。

- `production_registry_vst3_test_editor_reaches_same_instance_open_attempt`
- `production_registry_vst3_test_gain_reaches_same_instance_open_attempt`
- `production_registry_clap_test_editor_reaches_same_instance_open_attempt`
- `production_registry_clap_test_gain_reaches_same_instance_open_attempt`

補助証拠（canonical = mise）として `SYNVELIS_PLUGIN_DOCK_PROBE_DIR=evidence/sv176/s6-legs cargo test --locked -p synvelis-app --test plugin_dock_probe production_registry -- --nocapture` を実行し、exit 0・4/4 Pass を確認した。per-leg JSONL は `s6-legs/production-same-instance-*.jsonl`、log は `lane-logs/production-registry-probe.log` にある。なお test process cwd の関係で per-leg JSONL は一旦 crate-relative path に書かれたが、正規の `evidence/sv176/s6-legs/` へ移動済みである。

各 leg は explicit artifact を production registry で load/scan し、scan した descriptor を test-only runner の L1 route として composition-owned host に登録し、routing activation 後に project 発行の `StablePluginInstanceId` から `syn.plugin_dock.open` を実行する。観測された open verdict は `editor session: editor adapter declined: operation unsupported by adapter` であり、`live host endpoint is unavailable` ではない。したがって resolution は same composition-owned host endpoint に到達し、その後 L1 docked open が upstream 設計どおり typed `Unsupported` で停止した。この verdict は defined refusal であり、失敗でも Native Dock Pass でもない。

## Required / Deferred / NotApplicable 分類

| 項目 | 分類 | verdict | 理由 / 後続 |
| --- | --- | --- | --- |
| 明示 artifact registry、provenance、typed fail-closed | Required | Pass | 上記 canonical tests |
| production composition-owned host への explicit factory 登録 | Required | Pass | registry test と native check/build lane。L0 endpoint capability は upstream typed refusal のまま |
| `StablePluginInstanceId` → same host endpoint → editor session open attempt | Required | Pass（headless wiring） | 4 production registry probe legs |
| L1 docked/reparent | Required（upstream 現状の正直な記録） | Unsupported | upstream 設計上 Unsupported。Native Dock Pass に昇格しない |
| Native build/link | Required | Pass | `mise run build-app-native` exit 0。build/link 証拠であり実窓実行ではない |
| real OS window / real child HWND / pixel/input/IME/popup / PD-01〜07 | Deferred | NotRun | この partial slice の対象外 |
| production generic L1 runner | Deferred | NotRun | broader production host/control plane の残作業 |
| AU 実 load / AU 実 GUI | Deferred | NotRun | この slice では要求しない。`au=` spec は `UnsupportedFormat` |
| 市販 plugin / 物理機材 / computer-use 実 GUI | Deferred | NotRun | 対象外 |
| docs index | NotApplicable（worker） | NotRun | Coordinator が統合時に整備する。worker は編集しない |

## 残作業

- Issue #176 全体、real OS GUI、PD-01〜07、Mixer UX、system-wide scanner/cache/browser/trust policy、production generic L1 runner、Native Dock Pass。
- 現行 upstream pin で L0 in-process instance から `Send` endpoint を得る契約がないため、production routing activation に必要な upstream/product 側の endpoint 経路。
- branch head SHA と branch CI Run URL/状態は push 後に追記する。merge 後 exact target SHA の統合 CI は Coordinator が確認する。
