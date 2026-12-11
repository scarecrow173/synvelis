# TIM-03 S1 frame-indexed shape isolation verification (origin/main merge revalidation)

measurement head: `7a8f150c`（`Merge remote-tracking branch 'origin/main' into feat/127-frame-indexed-consumer-migration`、merge 取り込み main head `70649967`）。ruviform resolved revision は `52c99529ff97ed04b7f1f1051591a98a22711587`（`check-ruviform-rev` REV match、37 lockfile sources、`sync-ui-deps` synced @ 52c99529ff）。OS は Windows、arch は x86_64。

## merge freshness verdict

Judge REJECT の原因は main 進行による CONFLICTING/DIRTY のみ（ahead 21 / behind 23）だった。`origin/main` を merge し conflict を解消した結果:

- `Cargo.lock`: ruviform rev を `52c99529` に統一（main 側 `41b54eccc` は ancestor で rf#1261/rf#1263 fix を含まない）。main 側の他 lockfile 更新と新規 `ruviform-midi-device` package（TIM-02 dependency、rev を `52c99529` に揃えて統合）を保持。`cargo metadata --locked` で整合確認。
- `mise.toml` / `docs/specs/formal-verification.md` / `evidence/` 各 dir: auto-merge で clean（#978 Verification Specification 構造は main 版をそのまま保持。synvelis 側は当該 file 未変更）。
- merge 後の code 面の意味差分は main 側変更のみ（engine drain API 拡張、TIM-03 test call site 移行、routing_control、ui_ops、ctl-02、tim02 test 追加）。synvelis 側の frame-indexed 実装・oracle・test 期待値は merge で不変。

## lane evidence（merge head `7a8f150c`、64 lanes）

全 canonical lane の machine-readable ledger は `lane-ledger.jsonl`（64 lanes: lanes 1-25 は TIM-03/canonical 一式 + gateway check/lint/test、lanes 26-64 は残り 13 workspace member の check/lint/test 補完）。raw log/exit は `lane-logs/`。shape probe の rows/summaries は `rows-{vst3,clap}.jsonl` / `summary-{vst3,clap}.json`（`TIM03_S1_SHAPE_PROBE_DIR` override で本 dir に出力、merge head 束縛）。s1 rows は canonical path に merge head で再生成済み（`synvelis_sha=7a8f150c`）。merge 前 head rows は `prev-head-s1-rows/` に保存。

結果サマリ:

- Pass: fmt-check / check・lint・test（synvelis-app, synvelis-player, synvelis-gateway + 13 member crates）/ test-rt（205 tests）/ test-tim03-l1 / s1-vst3・s1-clap（35/35 rows each）/ shape-probe 両 ABI（18/18 exact each）/ production・dynamic-musical-transport（4 tests each）/ frame-boundary-matrix（48 tests）/ check-headless-deps / check-ruviform-rev / sync-ui-deps / prek-all-files / build-runner。
- Fail: `test-tim03-transport` のみ — 旧 evidence と byte 同一 signature の既存 Fail（automation gain oracle、`tim03_l1_transport_application.rs:474`、4 tests）。本 merge とは無関係で、別 Issue 対象として継続記録。
- `test-synvelis-app` 初回 exit 101 は rf1263 run と同一の一過性 os error 32 flake（plugin_dock_probe fixture staging）。同一 canonical command 再実行は 613 tests 全て Pass。ledger に両試行を記録。

## 残件

- `test-tim03-transport`: 既存 Fail（旧 evidence から継続、signature 不変）。本 PR 由来ではない別 Issue 対象。
- merge freshness は解消。PR 本文の head 束縛を merge 後 head へ更新する。
