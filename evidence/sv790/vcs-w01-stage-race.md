---
id: "EVIDENCE-SV790VCSW01StageRace"
type: "evidence"
status: "completed"
title: "SV790 VCS-W01 stage race/timing 診断と修正の実行証拠"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/790"]
  verifies: ["docs/test-specs/vcs-w01-stage.md"]
---

# SV790 VCS-W01 stage race/timing 診断と修正の実行証拠

## 対象

- 開始 base SHA: `74a835823db8f8eb88d69252609124474dd0b5f6`（`git fetch origin` 後の `origin/main`）
- 実装・検証 head SHA: `8edcb41fe34e98a995a36022a3fc44c05538ec6f`
- 補助証拠の head SHA 解釈: このファイル自体は evidence 専用の後続 commit に入る。上記はコードと文書を含む最終検証対象 head であり、evidence 追加による commit だけが PR head を進める。
- 対象テスト: `vcsw_stage_04_detects_worktree_edit_during_preparation`、`vcsw_stage_04_classifies_interrupted_backend_as_external_change`

## 分類

分類は **外部変更 race + fixture timing assumption（Linux で顕在化しやすい）** とする。CI flake そのものではないと判断する根拠は次の通り。

- 失敗した Ubuntu CI run 46933388539 では `[BackendFailure]`、期待は `[ExternalChange]`。同 run の Windows/macOS verify は pass し、直前差分 `86095c6a..4b041443` は TIM-02 のみだった。
- 旧 fixture は `index.lock` 出現を見て非原子的な `write`（truncate してから write）を注入していた。lock 作成は準備前なので、注入が `git update-index` の読み取り開始前・途中・後のどこに落ちるかは scheduler 依存だった。
- WSL Ubuntu 環境（kernel `6.6.87.2-microsoft-standard-WSL2`、git `2.43.0`）の補助 raw-git 再現では、16 MiB 入力を truncate/write しながら private index の `git update-index` を実行すると、stderr のない SIGBUS / shell exit 135 が 40 回中 35 回発生した。成功 5 回、失敗 35 回。コマンド `wsl bash /tmp/repro-git-race.sh`、script exit code 0。
- この raw-git 再現は製品テストそのものの再現ではない。CI ログには git stderr が残っていないため、SIGBUS が CI の実際の direct cause だったとは断定しない。ただし、同じ種類の非原子的外部編集が Linux で backend 子プロセスを中断しうることは直接確認できた。
- 旧製品コードは `update-index` 失敗後に外部変更を再観測せず `BackendFailure` に固定していた。外部編集が実際に起きた場合の分類として誤りであり、これは製品コード側の分類欠陥だった。

## 修正

- `stage.rs`: `update-index` 失敗後に HEAD、scoped index generation、生 index bytes、porcelain status、選択ファイルの filter 状態と content digest を再観測する。差異を確認できた場合は `ExternalChange`、確認できない場合は従来どおり `BackendFailure` とする。これにより fail-closed を弱めず、外部変更を backend 故障として誤分類しない。
- `stage.rs`: debug build で `STAGE_GIT_FAILURE` JSON を stderr に出す。boundary、operation、exit code、signal、パス伏字済み stderr を含む。公開 receipt の語彙は変更せず、credential helper は無効のまま。
- fixture: `write_atomic` を追加し、準備中編集を原子置換にした。`write_sparse` で 4 MiB の preparation-hold を置き、private index 出現を同期点にする `while_preparing` で注入位置を決定化した。
- test: `VCSW-STAGE-04-INTERRUPTED` で backend 失敗と外部編集が共存した場合の overall `ExternalChange`、path-level `Failed(BackendFailure)`、`Restored`、実 index 不変を直接検証する。`VCSW-STAGE-02` は外部変更がない backend 失敗が `BackendFailure` のままである control case。

## 実行証拠

machine-readable rows は [vcs-w01-stage-race.jsonl](vcs-w01-stage-race.jsonl)。補助証拠は canonical ではない。

| 検証 | OS / 環境 | 結果 |
| --- | --- | --- |
| `mise run check synvelis-library` | Windows 11 10.0.26300, rustc 1.99.1, mise 2026.11.2 | Pass, exit 0 |
| `mise run lint synvelis-library` | 同上 | Pass, exit 0 |
| `mise run test synvelis-library` | 同上 | Pass, exit 0。`vcs_w01_stage_apply` 11/11 を含む全 test pass |
| `mise run fmt-check` | 同上 | Unsupported（環境起因）, exit 1。`cargo fmt --all` 子プロセス起動が `os error 206`（ファイル名または拡張子が長すぎます）で失敗し rustfmt は実行されない。sv755 で観測済みの Windows 環境制限 |
| `mise exec -- cargo fmt -p synvelis-library -- --check`（fmt の補助証拠） | 同上 | Pass, exit 0 |
| target test 20 連続実行 | 同上、git 2.54.0.windows.1 | Pass, exit 0。20/20 で `Rejected` / `[ExternalChange]` / `Restored` / index bytes・listing 不変 |
| interrupted backend regression | 同上 | Pass, exit 0。`STAGE_GIT_FAILURE` は `boundary=PrepareIndex`、`operation=update-index`、exit 128、`fatal: failed to encode '<redacted-path>' from UTF-16LE to UTF-8` |
| `VCSW-STAGE-02` control | 同上 | Pass, exit 0。外部変更がない encoding failure は `[BackendFailure]` のまま |
| raw-git race reproduction | Ubuntu/WSL2, git 2.43.0 | 補助 Pass。40 回中 35 回 SIGBUS/exit 135、5 回成功。製品テストまたは CI runner そのものの再現ではない |

## 非主張と残件

- ローカル 20 連続 pass は Ubuntu CI での非再発を証明しない。Ubuntu verify job の pass と merge 後 main CI の再発非確認は PR/main CI 観測に委ねる。
- CI の失敗時 git stderr は保存されていないため、直接 cause は未観測。`STAGE_GIT_FAILURE` は再発時に boundary、exit/signal、伏字 stderr を残すために追加した。
- 最終照合後から rename までの worktree 変更を Git だけで排除できない既存の設計限界は残る。本 slice では公開契約や transaction 設計を変更していない。
- docs index（`docs/**/README.md`）は更新していない。Coordinator が統合時に整備する。
