# TIM-03 dynamic tempo edit matrix レビュー

評価対象は finite matrix の網羅性、fake/headless evidence の昇格禁止、event preservation、generation stale suppression、PPQN fail-closed、証跡の再現性。担当 worker が単独で作業する契約のため、独立レビュアーまたは Code Owner 承認を主張しない。実装後に時点と役割を分けた self-review / validation の記録である。

| Review pass | 指摘候補 | Validator の確認 | disposition |
| --- | --- | --- | --- |
| Evidence completeness | 初版では連続 edit の先頭 2 行に `expected` がなく、machine-readable schema を満たさない可能性があった。 | 2 行へ exact source identity / event preservation の expected を追加し、最終 JSONL 46 行で `expected` 欠損 0 件を確認した。 | commit `d3e34124` で修正済み。 |
| Static correctness | `run_state_case` が clippy `too_many_lines` に抵触した。 | geometry 解決を helper へ分離し、`#[allow]` は追加しなかった。`mise run lint synvelis-player` exit 0。 | commit `d3e34124` で修正済み。 |
| Evidence accuracy | unsupported row の初版文は `ProjectOp` 全体が tempo 関連 3 op のみであるかのように読めた。 | tempo に作用する利用可能 op と remove/update 不在へ文を限定した。 | commit `a7c35895` で修正済み。 |
| Negative semantics | boundary rows は valid generation-bound event の保存を含むが、stale negative の主証拠ではない。 | stale suppression の authoritative negative は `generation-bound-seek-stale-suppression` row とし、検証記録でその旨を区別する。boundary rows の exactly-once/frame offset 判定とは分けて読む。 | 非ブロッキングな読み方の明確化。Pass の根拠を stale negative だけにはしていない。 |
| Infrastructure | canonical `fmt-check` は Windows path length の `os error 206` で rustfmt 起動前に失敗した。 | package-scoped rustfmt exit 0 を補助証拠として残し、canonical failure を代替合格にしない。 | InfrastructureFailure として継続記録。 |
| Scope escalation | fake plugin の positive を real ABI/app L1/GUI/EXT-L3 に読み替える危険がある。 | JSONL 全行に `real_abi/gui_l2/ext_l3: NotRun` を保持し、検証記録と PR で昇格禁止を明示した。 | 受入境界を明記。 |

判定: ACCEPT WITH NON-BLOCKING NOTES。本 slice 内で確認済みの P0/P1 blocker は 0。canonical `fmt-check` は未解消の InfrastructureFailure として残し、GUI/EXT-L3・3OS・統合 CI の承認は含めない。
