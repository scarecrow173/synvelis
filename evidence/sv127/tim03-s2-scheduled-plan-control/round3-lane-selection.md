# round-3 proportional lane selection

## measurement HEAD

`origin/main` `a6c6ceeb27ef51e9e5201e662aa94008523ab930` まで取り込んだ merge commit `a1046154b2e552be8dd92d9d488b50fec078580a` を round-3 measurement HEAD とする。merge は textual conflict なしで完了した。round-2 の `df38545fbd1755dbb6cc64810aa492a338d78a7f` 実測は破棄せず、直交 lane では維持する。

## main delta の cone

`a8347955..a6c6ceeb` は `crates/synvelis-app/src/app.rs`、`crates/synvelis-app/src/composition.rs`、`crates/synvelis-app/src/bin/synvelis-native.rs`、`pc_c4_webview_composition.rs`、`tim04_project_switch_reattach.rs` を変更/追加する。TIM-04 project-switch engine re-attach は production composition、routing generation activation、endpoint rebind、report drain pairing に接続する。TIM-03 S2 の変更主体は engine/player 側だが、S2 real-ABI integration test は composition root 経由で engine を組み立て、generation activation 後に scheduled plan install を通すため、compile-level interference と activation/composition regression を比例範囲で再検証する。

## 再実行する lane

| lane | 再実行理由 |
| --- | --- |
| 2 `check synvelis-player` | merge 後 workspace compile-level interference 確認。 |
| 3 `check synvelis-app` | 変更された app/composition の直接 compile cone。 |
| 4 `lint synvelis-player` | merge 後 workspace lint-level interference 確認。 |
| 5 `lint synvelis-app` | 変更された app/composition の直接 lint cone。 |
| 7 `test synvelis-app` | `tim04_project_switch_reattach` / `pc_c4_webview_composition` を含む app integration 非回帰。 |
| 12 runner build | lane 25/26 artifact runner を merge 後 SHA で確実に再 build する。 |
| 13 `test-tim03-l1` | composition/activation を通る baseline L1 process oracle。 |
| 14 `test-tim03-transport` | transport application が activation 後 routing path に乗る最小 integration lane。 |
| 23 `test-tim03-frame-boundary-matrix` | frame/boundary activation exactness の代表 matrix。 |
| 24 `test-pc-c4-l1` | out-of-process real ABI binding/composition path。lease 外 JSON side effect は再び restore する。 |
| 25 S1 artifact | S1 matrix が同一 composition/activation 経路を使うため corrected mise shape で再測定。 |
| 26 S2 artifact | S2 scheduled plan install の主 integration lane。corrected mise shape で JSONL を再生成。 |
| 15-22 TIM-03 integration matrices | 各 test が production composition/activation seam を直接利用するため conservative に再実行する。初版選別では代表 lane 集約を検討したが、直接 import を確認して個別再実行へ修正した。 |

補助 compile/feature cone として `check-app-webview` / `lint-app-webview` / `check-app-native` / `lint-app-native` を実行する。これらは 27 lane ではなく、main delta が webview/native entrypoint と webview composition test に触れるための追加 compile/lint 証拠である。`test-app-webview` は default lane7 executionと webview check/lint でカバーされる重複実行と判断し、round-3 の必須証拠から外した。なお optional compile を一度開始したが、test 実行前に比例外として中断し、その partial log は verdict に使用しない。

## df38545f 実測を維持する lane

- lane 1 fmt-check: check/lint 要求には含めず、format semantics も変更されていない。canonical InfrastructureFailure/mirror Pass の disposition は round-2 のまま維持し、mixed SHA を ledger に記録する。
- lane 6 player unit、lane 8 RT、lane 9 MSRV、lane 10 headless deps、lane 11 ruviform rev: main delta は player/render/gateway/dependency pin を変更せず、app composition/reattach に対して直交または compile lane で代理捕捉できる。

round-3 では lane 27 prek も evidence 更新後の最終 tree で再実行するため、維持対象に含めない。

この選別は「再実行しない lane は risk がない」という意味ではない。mixed SHA evidence であることを ledger と PR 本文に明示し、直交 laneの round-2 実測を current-main integration evidence に昇格しない。
