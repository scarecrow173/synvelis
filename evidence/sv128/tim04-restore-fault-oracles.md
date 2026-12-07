# sv128 TIM-04 restore fault oracle evidence

本 evidence は `feat/128-tim04-fault-oracles` の headless fault-oracle sliceについて、実 lane outputと実 fault oracle実行から生成した。前段 evidenceの文字列置換や template複写は使っていない。対象 HEAD（artifact generation HEAD / measurement HEAD）は `8e0f52cb75176374b90609737cb13ec5191b6518`、OS/arch は Windows/AMD64 である。

## Fault matrix

| oracle | verdict | measured stream / positive control |
| --- | --- | --- |
| TIM04-RFO-E01 Invalidated | Pass | tracker publication+structural invalidation、bytes `state`、record `invalidated`、top-level degraded |
| TIM04-RFO-E02 Unknown | Pass | real tracker initial `Unknown`、bytes `state`、record `unknown`、top-level degraded |
| TIM04-RFO-E03 re-enumerate Err | Pass | `HostError::PluginFailed`、bytes `state`、stage `reenumerate_parameters`、lifecycle `Initialized` で activate/start未到達 |
| TIM04-RFO-E04 Current/Unsupported | Pass | `Current` positive controlは restored/applied、既存 `Unsupported` は degraded非回帰 |
| TIM04-RFO-C01 coverage-only | Pass | `endpoint_without_project_processor` 1件、bytes適用、verdict/execution degraded、reason `coverage_mismatch` |
| TIM04-RFO-L01 activate prefix | Pass | independent log `stop_processing→deactivate→restore_state→enumerate_parameters→activate`、startなし、stage `activate` |
| TIM04-RFO-L02 start prefix | Pass | independent log `activate` まで進み `start_processing` で停止、stage `start_processing` |
| TIM04-RFO-S01 directory store fault | Pass | positive read後に blob pathを directory化、`StoreFailed/blob_read`、Missingと区別、hook 0 |
| TIM04-RFO-S02 production bundle fault | Pass | positive reload `restored` 後に digest blobを directory化、exact cause/top-level `store_failed`、hook count不変 |
| TIM04-RFO-N01 existing regressions | Pass | endpoint unavailable、stale generation、restore hook failure、BestEffort、mixed partial、missing/corrupt blobの既存分類が非回帰 |


各 oracleの machine-readable rowは `evidence/sv128/tim04_restore_fault_oracles.jsonl` にある。`observed` の値は、対象 testが receipt/独立 streamについて実際に assertし、対応 laneが exit 0で完了した測定値である。fault未発生、positive control欠落、skip/ignored/artifact absentを Passに数えていない。

## Canonical lane ledger

| lane | canonical command | execution shape | OS/arch | start HEAD | end HEAD | worktree status 要約 | exit | verdict | log SHA-256 | exit SHA-256 | first failure / note |
| --- | --- | --- | --- | --- | --- | --- | ---: | --- | --- | --- | --- |
| `lane01-fmt-check` | `mise run fmt-check` | `mirror exact-commit: mise run fmt-check` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `d9e30b38ec3f2bb2561f7d67fe2080be9bc7db4e4d6053fb11b0302d36847184` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | dispatch path は os error 206 InfrastructureFailure、exact-commit mirror で exit 0 |
| `lane02-check-synvelis-app` | `mise run check synvelis-app` | `mise run check synvelis-app` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `3491a9ca23eafcf003f5979997eacbae837c4eb7cb0440447a5c459b25aade4b` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | app typecheck |
| `lane03-lint-synvelis-app` | `mise run lint synvelis-app` | `mise run lint synvelis-app` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `1e6be0da8c7d0e069997afd3c480c9f0f9d428367ee6103b8c25e451ab6bea81` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | app clippy -D warnings |
| `lane04-test-synvelis-app-lib-composition` | `mise run test synvelis-app --lib composition` | `mise run test synvelis-app --lib composition` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `24b4e7d79df1a71f4fb6c4b25236653343b1e72ba65cadefcf3c7df215915df7` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | composition unit oracles |
| `lane05-test-synvelis-app-tim04-restore-at-attach` | `mise run test synvelis-app --test tim04_restore_at_attach -- --test-threads=1 --nocapture` | `mise run test synvelis-app --test tim04_restore_at_attach -- -- --test-threads=1 --nocapture` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `d67807ca0ae12eac1f4f91448767d6a8fb6b1d230bc7467c8b75a151281403ed` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | production restore oracles |
| `lane06-test-synvelis-app-tim04-project-switch-reattach` | `mise run test synvelis-app --test tim04_project_switch_reattach` | `mise run test synvelis-app --test tim04_project_switch_reattach` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `b669b49da86700e7a708de20cf668b9c977cc65a4dc46ac7709694c6eb931d77` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | project-switch regression |
| `lane07-test-synvelis-app` | `mise run test synvelis-app` | `mise run test synvelis-app` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `a6d8df23b7da3894cff960b4f1da0b4154139d3584d827b3aa3701996effc9f5` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | app package full |
| `lane08-check-synvelis-project` | `mise run check synvelis-project` | `mise run check synvelis-project` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `d02d906dbe49bf90fae9a4509e0e411d38152b11921340c6f8d6cbe791425511` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | project typecheck |
| `lane09-lint-synvelis-project` | `mise run lint synvelis-project` | `mise run lint synvelis-project` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `bf165794eb2796d75e4b737fc0f3d4a2d5208d75d4dc7ab972893f839421504b` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | project clippy -D warnings |
| `lane10-test-synvelis-project-plugin-state` | `mise run test synvelis-project --test plugin_state -- --test-threads=1 --nocapture` | `mise run test synvelis-project --test plugin_state -- -- --test-threads=1 --nocapture` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `015620a3e8752bc0cbc1e6e2d9a641e90ddae293d228a1a8adf6f7997bf7eb81` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | plugin-state focused |
| `lane11-test-synvelis-project-tim04-restore-at-attach` | `mise run test synvelis-project --test tim04_restore_at_attach` | `mise run test synvelis-project --test tim04_restore_at_attach` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `ad7cd95be268b1652db7e8f9aedb0aa1cfe3ddfbe8e3d4da011a3f8a6167d8c0` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | project restore contract |
| `lane12-test-synvelis-project` | `mise run test synvelis-project` | `mise run test synvelis-project` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `e70c8397c94831a2e5a639c30f47bd69142201dd0e2d860e35a713beaa31e4de` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | project package full |
| `lane13-test-rt` | `mise run test-rt` | `mise run test-rt` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `1a1286f98183131ef53e862fada36a732bc38956480901d4cb86f01c779eacf8` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | RT no-alloc/no-block |
| `lane14-check-headless-deps` | `mise run check-headless-deps` | `mise run check-headless-deps` | Windows/AMD64 | `8e0f52cb7517` | `8e0f52cb7517` | tracked clean / untracked は evidence artifact のみ | 0 | Pass | `43300f4b506fd23f3bcc0bd5b6f209345d7950b600b524d4e820a6fc97a9b05c` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` | headless dependency guard |

lane05/lane10では、miseが最初の `--` を task separatorとして consumeする実測があるため、cargo separatorを残す execution shapeは `-- -- --test-threads=1 --nocapture` となった。canonical taskと引数自体は変えていない。最初の実行で separatorが落ちた raw logは失敗証拠として扱い、Passには使っていない。

## fmt mirror / InfrastructureFailure

dispatch worktreeでの `mise run fmt-check` は Windows `os error 206` で exit 1 だった（`lane01-fmt-check-dispatch.log.txt` / `.exit`）。これは product failureと分離した InfrastructureFailureである。事前承認手順どおり exact-commit mirror `G:/sv128tim04faultfmt` を作成し、HEAD/tree/status/diff/hash-objectを照合したうえで mirrorで `mise run fmt-check` を実行し exit 0を得た。照合と cleanupは `lane01-mirror-verification.txt` に記録され、mirrorは削除済みである。

## Fixed-point SHA chain

lane artifact generation HEAD Xは `8e0f52cb75176374b90609737cb13ec5191b6518` である。laneはこのHEADで実行した。evidence/docs commit後の final HEAD Yはこのファイル自身を含むcommitなので cryptographicな自己参照としてファイル内へ確定値を書けない。したがって、Y、XからYまでの measurement surface diff、および確認 command/resultは PR本文へ記録する。evidence生成後に code/config/testへ差分が出た場合は fixed-point主張をせず影響 laneを再実行する。

## Worktree status 要約の導出

lane 実行中の per-lane `git status` は逐次 capture していない。ledger の worktree status 列は次の事実から導出した復元値である: (1) 全 lane で start HEAD と end HEAD が `8e0f52cb75176374b90609737cb13ec5191b6518` に一致し lane 間で commit が挟まっていない、(2) lane runner は `evidence/sv128/verification-logs/` 配下にしか書き込まない、(3) lane 完了直後の `git status --short` は untracked の evidence artifact のみで tracked diff はゼロだった。したがって全 lane で「tracked clean / untracked は evidence artifact のみ」が成立する。逐次 capture でないことを隠さずここに記録する。

## Provenance incident: lane10 hash 不整合の原因解明（gate 指摘対応）

初版 evidence で lane10 の記録 hash `f7914bb858e7…`（3847 bytes 相当）と commit 済み artifact の実 hash `015620a3e875…`（3846 bytes）が一致しなかった。原因を以下のとおり特定した。

1. lane runner が capture した lane10 raw output は末尾が LF 2 個連続の形（余分な trailing LF 1 個を含む 3847 bytes）だった。
2. 初版 machine-audit は commit 前の byte に対して hash を計算し `f7914bb858e7…` を記録した。
3. evidence commit 時に prek `end-of-file-fixer` hook が同ファイルを末尾 LF 1個の形へ normalize（3847→3846 bytes）し、re-add 後に hook-normalized byte が commit された。
4. hook による byte 変換後に hash が再計算されなかったため、記録と最終成果物が乖離した。

検証: 現行 artifact bytes に LF 1個を追加した 3847 bytes の SHA-256 は `f7914bb858e7…`（初版記録値）と完全一致する。したがって初版記録 hash は実 lane output に対して正しく、差異は hook の EOF normalize 1 byte のみであり、log 本文内容に改変はない。この修正版では audit 対象 hash を hook 通過後の最終 commit byte（hook-stable）から再計算している。lane artifact は前回 commit で hook を通過済みかつ今回変更しないため、commit 時に byte が変わらず hash が再現する。手順上の教訓（audit は hook normalize 後の最終 byte に対して行う）を本節に記録する。

## 機械一致監査

生成時に lane id、exit integer、raw `.log.txt` SHA-256、`.exit` SHA-256、start/end HEAD、OS/archを再計算し、ledger/JSONLへ書いた値と照合した。audit結果は `evidence/sv128/verification-logs/tim04-restore-fault-oracles/machine-audit.json`、不一致数は 0 を期待値とする。audit自体の実行出力は `machine-audit.txt` に残す。

## Local/integration区別

本ファイルと lane artifactは worker local verificationである。integration verificationは merge後の対象 SHAに対する CI証拠であり、local Passを integration acceptanceと混同しない。GitHub checksの有無と branch CI状態は PR本文で開示する。

## pstack Verification

Runtime Verificationは canonical lane実行と fault oracle実測。Formal Verification、session-subagent/独立 reviewは NotRunである。reviewなしを隠さない。

## Lease/deviation

lease内だけを変更した。docs indexは編集・再生成していない。index未同期は Coordinatorが統合時に整備する。lease外ファイルは read-only参照に留めた。
