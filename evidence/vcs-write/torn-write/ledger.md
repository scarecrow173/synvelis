# VCSW-FAULT-04-TORN — Apply journal / bundle torn write

## 対象と範囲

- Synvelis SHA: `a19d10c75a94a741d30e35cb41a04ffd5756bf8f`（`origin/main` `20ae9f0379348cf5c388a499b6fcfacba48b66e0` 上の torn write slice commit）
- Ruviform SHA (`Cargo.lock`): `52c99529ff97ed04b7f1f1051591a98a22711587`
- OS: Microsoft Windows NT 10.0.26300.0, arch X64
- slice: synvelis#760 の最初の実装 slice。`VCSW-FAULT-04` の torn write 補助 Case として、staged publish 中断が残し得る disk state を `synvelis-project` の新規 test target `vcs_w06_torn_write`（6 tests）で検査する。
- Case ID と oracle の正本は [W06 test-spec](../../../docs/test-specs/vcs-w06-integration.md) の `VCSW-FAULT-04-TORN-JOURNAL` / `VCSW-FAULT-04-TORN-BUNDLE`、実行 lane の記録は [fault matrix test-spec](../../../docs/test-specs/vcs-write-fault-matrix.md) の Apply torn write slice 節を参照する。
- 真の電源断（dirty page 喪失）・OS レベルの publish 中断・3OS・GUI-L2・EXT-L3 はこの ledger で Pass にしない。final matrix の `Apply の電源断・torn write` lane の verdict は変更しない。

## disk state の分類

`ruviform-io-file` の staged publish は `<name>.rvf-tmp-<token>` sibling への書き込み後に atomic rename で公開する。中断が残し得る状態は三形態に限られる。

- temp leftover: final 名が未公開で staged temp だけが残る（journal `<key>.json.rvf-tmp-*`、bundle `HEAD.rvf-tmp-*` / `snapshots/r<N>.json.rvf-tmp-*`）。
- torn final: final 名に切り詰め・破損した bytes が存在する（journal record JSON、bundle `HEAD`、`snapshots/r<N>.json` envelope）。process kill では非破壊的に作れないため注入する。
- orphan / foreign: HEAD が指さない snapshot、または key は一致するが intent digest の異なる journal record。

process kill 境界は `vcs_w06_process_recovery`（journal `Pending` 後の実 child kill）と opt-in `test-project-real-fs`（bundle の kill-mid-publish、SV84-REAL-01..03）が担当する。本 slice は同一 SHA でそれらを再実行し、disk-state 注入側の oracle を補う。

## 観測 evidence

canonical command: `mise run test synvelis-project --test vcs_w06_torn_write -- -- --nocapture`（exit 0、6 passed / 0 failed / 0 ignored）

```text
VCSW-FAULT-04-TORN-JOURNAL-TEMP leftover=true outcome=Applied revision=1 replay=1 undo=1->2
VCSW-FAULT-04-TORN-JOURNAL-RECORD outcome=JournalUnavailable retries=2 preserved=true
VCSW-FAULT-04-TORN-JOURNAL-FOREIGN outcome=JournalIndeterminate retries=2 preserved=true
VCSW-FAULT-04-TORN-BUNDLE-LEFTOVERS temps=2 orphan=1 head=r1.json revision=1
VCSW-FAULT-04-TORN-BUNDLE-HEAD load=err save=conflict preserved=true
VCSW-FAULT-04-TORN-BUNDLE-SNAPSHOT load=err resave=conflict forward=r1.json
```

| oracle | 結果 | evidence |
| --- | --- | --- |
| `VCSW-FAULT-04-TORN-JOURNAL` staged temp | Pass | `vcsw_fault_04_torn_journal_staged_temp_is_inert`: `<key>.json.rvf-tmp-*` leftover があっても `DirectoryApplyJournal::load` は record なしを返し、Apply は `Applied`（Live `theirs`・revision 0→1）、record は通常 publish、replay は同一 receipt で二重適用なし、一度の Undo で `ours`・revision 2 へ進む |
| `VCSW-FAULT-04-TORN-JOURNAL` torn record | Pass | `vcsw_fault_04_torn_journal_record_fails_closed`: serialize 済み record の切断 bytes は `load` が `ApplyJournalError::Io`、apply が `JournalUnavailable`（effects は live/undo/engine applied なし）。record bytes・Live・revision・`peek_raw_id`・Undo は不変で、2 回の再試行も同じ拒否に収束し record は上書きも削除もされない |
| `VCSW-FAULT-04-TORN-JOURNAL` foreign record | Pass | `vcsw_fault_04_foreign_journal_record_is_indeterminate`: key 一致・intent digest 不一致の parse 可能 record は `JournalIndeterminate`・effects なしで fail-closed。同じく状態不変・record bytes 不変・再試行収束 |
| `VCSW-FAULT-04-TORN-BUNDLE` leftovers | Pass | `vcsw_fault_04_torn_bundle_leftovers_are_inert`: snapshot/HEAD の temp sibling と `r99.json` orphan があっても `head()`/`head_revision`/`read_snapshot`/`load` は HEAD 指しの正常 snapshot を返し、unconditional 前方 save（revision 1）が publish・HEAD 前進し、`load` で `theirs`@revision 1 を再現。残滓は自動削除されず観測可能 |
| `VCSW-FAULT-04-TORN-BUNDLE` torn HEAD | Pass | `vcsw_fault_04_torn_bundle_head_fails_closed`: `HEAD` の切断 bytes（`r0.jso`）は `head()` が生 bytes を返す一方、`head_revision` は non-canonical として `Err`、`load` は `Err` で直前の正常 state（Live/revision/saved）を保持、CAS `save` は `Conflict` で拒否し HEAD bytes を修復しない。再 `load` も同じ拒否 |
| `VCSW-FAULT-04-TORN-BUNDLE` torn snapshot | Pass | `vcsw_fault_04_torn_bundle_snapshot_fails_closed`: HEAD が指す `r0.json` の切断 envelope は `load` を `Err` にし直前 state を保持、同名 immutable snapshot への再 `save` は等価性を証明できず `Err` で torn bytes と HEAD を保持。前方 revision への publish は `r1.json` 新名で回復し torn `r0.json` は参照されない orphan として残る |
| journal process kill | Pass（既存 lane の同一 SHA 再実行） | `vcs_w06_process_recovery`: `VCSW-FAULT-04-process ` 観測行、1 passed |
| bundle kill-mid-publish | Pass（既存 lane の同一 SHA 再実行） | `test-project-real-fs`（SV84-REAL-01..03、opt-in）: 3 passed、`CASE=SV84-REAL-*` 観測行 |
| merge journal 回帰 | Pass | `vcs_w06_merge_faults`: 5 passed / 0 failed |
| package 回帰 | Pass | `mise run test synvelis-project`: 808 passed / 0 failed / 3 ignored（ignored は既存 real-FS opt-in lane） |

## 残る制限（Pass とみなさない）

- 本 slice は disk-state の注入であり、真の電源断（OS の dirty page 喪失）ではない。process kill も dirty page を失わせない。電源断相当は引き続き NotRun / EXT-L3 の範囲である。
- torn final state は FS が atomic rename を保証しない場合やメディア破損でのみ自然発生する。本 slice は発生可能性ではなく「その状態が存在したときの fail-closed 契約」を検査する。
- `DirectoryApplyJournal` / `DirectoryBundleStore` 以外の durable 面（Git object store、remote transport、OS audio 経路）は対象外である。
- 親 `VCSW-FAULT-04` の他 lane（process recovery・terminal publish failure）や final matrix の他 verdict を本 slice で変更・昇格しない。

## Required / NotRun / Unsupported matrix

| case / lane | 状態 | 理由 / 後続 |
| --- | --- | --- |
| `VCSW-FAULT-04-TORN-JOURNAL` | Pass (Windows OS-L1 disk-state 注入) | 上記 oracle。OS-level 中断・電源断の evidence ではない |
| `VCSW-FAULT-04-TORN-BUNDLE` | Pass (Windows OS-L1 disk-state 注入) | 上記 oracle。同上 |
| 真の電源断・torn write（final matrix lane） | Deferred / NotRun 継続 | dirty page 喪失は非破壊的に自動化不能。final matrix 再実行で統合判定 |
| `VCSW-FAULT-04` process recovery | Pass（既存 lane 同一 SHA 再実行） | `vcs_w06_process_recovery` |
| SV84-REAL-01..03（bundle kill-mid-publish） | Pass（opt-in lane 同一 SHA 再実行） | `test-project-real-fs`。Indeterminate 誘発・真 power-loss は従来どおり NotRun |
| macOS/Linux OS-L1 | NotRun locally | Windows 1OS のみ。merge 後対象 SHA の CI evidence で確認 |
| GUI-L2 / EXT-L3 | NotRun | headless/disk-state のみ |

## 実行コマンド

| command | log | exit | status |
| --- | --- | ---: | --- |
| `mise run test synvelis-project --test vcs_w06_torn_write -- -- --nocapture` | `torn-write.log` | 0 | Pass（6 passed） |
| `mise run test synvelis-project --test vcs_w06_merge_faults -- -- --nocapture` | `merge-faults.log` | 0 | Pass（5 passed） |
| `mise run test synvelis-project --test vcs_w06_process_recovery -- -- --nocapture` | `process-recovery.log` | 0 | Pass（1 passed） |
| `mise run test-project-real-fs` | `real-fs.log` | 0 | Pass（3 passed、SV84-REAL-01..03） |
| `mise run fmt-check` | `fmt.log` | 0 | Pass |
| `mise exec -- cargo fmt -p synvelis-project -- --check` | `fmt-package.log` | 0 | Pass（補助証拠） |
| `mise run check synvelis-project` | `check-project.log` | 0 | Pass |
| `mise run lint synvelis-project` | `lint-project.log` | 0 | Pass |
| `mise run test synvelis-project` | `test-project.log` | 0 | Pass（808 passed / 0 failed / 3 ignored） |
| `mise exec -- prek run --all-files` | `prek.log` | 0 | Pass |

`checks.json` に各 command の対象 SHA・OS・arch・開始/終了時刻・exit code・log を記録する。`run.ps1` が同じ手順を再実行する。RT・production コードは変更していないため `test-rt` は再実行しない。

## 監査

[audit.ps1](audit.ps1) は次を fail-closed で確認し、結果を [audit.json](audit.json) に残す。

- 10 コマンドが同一 SHA で exit 0 であること（`fmt-check` のみ Windows コマンド長制限 `os error 206` の環境依存失敗を許容し、package fmt を補助証拠とする）。
- 検証 SHA から `crates/`、`Cargo.toml`、`Cargo.lock`、`mise.toml` が変わっていないこと。
- `VCSW-FAULT-04-TORN-*` 観測行と test count が log に存在すること。
- `vcs_w06_git.rs` が定義する 3 個の合成 canary 値が本証拠ファイルに存在しないこと。canary 値そのものは台帳へ転記しない。
- 本台帳と更新した test-spec のローカルリンクが存在すること。
- `git diff --check` が通ること。

## 判断した代替案

- 実際に publish を途中で止める fault-injection seam を production code に追加する案は、公開契約と RT 非干渉境界を広げるため採用しない。disk state を test 側で直接植える方式にした。
- torn final を process kill の繰り返しで偶然作る案は timing 依存で再現性がないため採用しない。切断 bytes を直接書き込んだ。
- journal の torn record を `JournalIndeterminate` に寄せる案は、parse 不能 record が「試行の有無を証明できない」以上 `JournalUnavailable`（Io）で fail-closed する現行契約が正しいため採用しない。両者を別 Case として区別した。
- `real_fs_probe` の kill-mid-publish を本 slice の Pass に転用する案は、process kill が dirty page を失わせず torn final を保証しないため採用しない。同一 SHA の再実行 evidence として併記するに留めた。
