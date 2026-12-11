# TIM-03 S1 frame-indexed shape isolation analysis (origin/main merge revalidation)

## 結論

`origin/main`（merge 時点 head `70649967`、PR #978 verification spec / #977 fault matrix / TIM-02 OS-endpoint MIDI input / ctl-02 系を含む 23 commits）を `feat/127-frame-indexed-consumer-migration` へ merge し、merge head `7a8f150c` で全 canonical lane を再検証した。

- **merge conflict は `Cargo.lock` のみ**: ruviform pin 行 36 hunk（全て 1v1 の `source =` rev 行）+ main 側で新規追加された `ruviform-midi-device` package block 1 件。解消は ruviform rev を `52c99529ff97ed04b7f1f1051591a98a22711587` に統一（`41b54eccc` は `52c99529` の ancestor であり、TIM-03 lane が必要とする rf#1261/rf#1263 fix を含まない）。gpui pin（`v0.2.2-rf2` / `b3144f28`）は両側同一で変更なし。他 git source なし。`cargo metadata --locked` で lockfile 整合を確認済み。
- **merge が持ち込んだ main 側変更**: `synvelis-app`（engine.rs `control_drain_reports_with_project` 追加と TIM-03 test 4 file の call site 移行、composition.rs / ui_ops.rs / app.rs / lib.rs、tim02_os_endpoint_midi_input.rs 新規 test）、`synvelis-player`（host.rs / lib.rs / routing_control.rs、ctl_02.rs test）、`synvelis-gateway`（formal_journal test +3 行）、`docs/specs/formal-verification.md`（#978 Verification Specification への全面改訂。synvelis 側は未変更のため main 版をそのまま採用）、`mise.toml`（`test-tim02-os-endpoint` lane 追加。TIM-03 lane 群とは別領域で clean merge）、`evidence/sv659/`（slice47 群。本 PR の `evidence/sv127/` と disjoint）。
- **TIM-03 系 lane は merge 後も全て Pass を維持**: s1-vst3/s1-clap 35/35 rows、shape probe 両 ABI 18/18 exact、production/dynamic-musical-transport 4 tests 各 Pass（observed `[704]`/`[640]` expected 一致を維持）、frame-boundary-matrix 48 tests Pass、test-tim03-l1 2 tests Pass。merge で挙動変化なし。
- `test-tim03-transport` は旧 evidence と byte 同一 signature の既存 Fail（automation gain oracle、`tim03_l1_transport_application.rs:474`、4 tests）で、本 merge とは無関係。別 Issue 対象として継続記録する。

## 検証範囲の判断（64 lanes 全実施の理由）

conflict 自体は Cargo.lock rev 行のみだが、merge は main 側の `synvelis-app`/`synvelis-player` 実装変更（engine の drain API 拡張、routing_control、ui_ops、composition）と TIM-03 test file 自体の変更（`control_drain_reports_with_project` への移行）を取り込んでおり、textual conflict が無くても TIM-03 lane が通る transport/attach 経路に直接影響し得る。前回 evidence（rf1263）と同じ 64 lane 形状を merge head で再実施し、差分は gateway を primary 群へ移した編成のみ（lane 総数は同じ 64）。synvelis-gateway は main が test file を変更したため check/lint/test を primary に追加した。

## test-synvelis-app の一過性 Fail（正直な記録）

初回実行（lane-logs/test-synvelis-app.log、exit 101）で `plugin_dock_probe.rs` の 2 test が fixture staging `sha256_hex` read で Windows os error 32（sharing violation）を返し panic。rf1263 run と同一の flake signature であり、失敗位置は fixture file read で click scheduling・transport oracle とは無関係。同一 canonical command の再実行（lane-logs/test-synvelis-app-rerun.log）は 613 tests / 96 binaries 全て Pass（当該 2 test も `ok`）。oracle 緩和・test 変更は行っていない。

## shape probe / s1 rows の扱い

- shape probe は `TIM03_S1_SHAPE_PROBE_DIR=evidence/sv127/tim03-s1-frame-indexed-shape-isolation-merge-70649967` で再実行し、`rows-{vst3,clap}.jsonl`（各 18 rows）と `summary-{vst3,clap}.json` を merge head 束縛で記録した。
- s1 arbitrary-interior-scheduling は canonical 出力先 `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{vst3,clap}.jsonl` が test により merge head rows（各 35/35 pass、`synvelis_sha=7a8f150c`、`ruviform_resolved_revision=52c99529…`）で上書き再生成された。merge 前 head（`1d61199d` 束縛）の rows は本 dir の `prev-head-s1-rows/` に保存。synvelis 側コード・oracle は変更していない（merge のみ）。

## 残件

- `test-tim03-transport`: 既存 Fail（旧 evidence から継続、signature 不変）。本 PR 由来ではない別 Issue 対象。
- merge 後 head での freshness は本 evidence で解消。次回 Judge REJECT 時は blocked 確定の boundary に従う。
