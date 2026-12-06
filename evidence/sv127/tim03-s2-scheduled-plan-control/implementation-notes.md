# TIM-03 S2 implementation notes

## 実装責務

- Branch: `feat/127-tim03-s2-plan-params-midi`。
- ordered canonical scheduled batches は transport commands、automation replacement plans、musical-transport refreshes、MIDI replacement plans を caller order で保持する。legacy S1 request fields は canonical `items` array がない場合だけ受け付け、両者の混在は typed conflict とする。
- `boundary_stage_window_scheduled` は caller-order の absolute epoch-scoped apply frame を materialize し、nonzero monotonic correlation token を採番し、install plan を enqueue 前に mint する。install composition は caller order で prepare し、同一 batch 内の後段 replacement が先段 automation/MIDI/musical events を保持するようにする。upstream `ScheduledControlGroup` は exactly one に限定し、validation/oracle/atomic enqueue 失敗時は prepared install composition を rollback する。
- `ParamDispatch` は consumer-side scheduled-install ledger を所有する。record は upstream atomic acceptance 後だけ `Prepared` → `Queued` へ遷移し、rollback は prepared record removal と pre-batch composition restore を行う。applied receipt は token と plan generation で correlation し、generation rewrite 後も prepared-write evidence を保持して `applied_frame` を埋める。
- app conversion は同一 canonical batch 内の複数 automation item を caller order で project tempo map 経由の frame position へ変換する。
- player evidence test `tim03_musical_transport_plan.rs` は MIDI replacement 内の same-batch automation preservation、prepared-to-queued ledger transition、previous-generation chaining、rollback restore を cover する。

## round-2 verification 状態

- round-2 は設計実装の再変更ではなく、`origin/main` 取り込み後の current-head evidence 再測定である。measurement HEAD は `df38545fbd1755dbb6cc64810aa492a338d78a7f`。
- lane 1 fmt-check は canonical direct execution が Windows `os error 206` の InfrastructureFailure、HEAD/tracked diff 同一性確認済み mirror が exit 0。詳細は `fmt-check-mirror.md`。
- lane 2-26 は post-merge HEADで再実行した。canonical lane 2-24 は exit 0 を確認し、lane 25/26 は documented-shape separator failure を記録した上で corrected mise separator invocation が exit 0。詳細は `lane-ledger.md` と `separator-disposition.md`。
- artifact JSONL 再生成結果:
  - `tim03-s1-arbitrary-interior-scheduling/clap.jsonl`: rows=35, verdicts={'pass': 29, 'unsupported': 6}, synvelis_sha=['df38545fbd1755dbb6cc64810aa492a338d78a7f']
  - `tim03-s1-arbitrary-interior-scheduling/vst3.jsonl`: rows=35, verdicts={'pass': 29, 'unsupported': 6}, synvelis_sha=['df38545fbd1755dbb6cc64810aa492a338d78a7f']
  - `tim03-s2-scheduled-plan-install/clap.jsonl`: rows=77, verdicts={'pass': 54, 'unsupported': 23}, synvelis_sha=['df38545fbd1755dbb6cc64810aa492a338d78a7f']
  - `tim03-s2-scheduled-plan-install/vst3.jsonl`: rows=77, verdicts={'pass': 54, 'unsupported': 23}, synvelis_sha=['df38545fbd1755dbb6cc64810aa492a338d78a7f']

- artifact schema/false flag validation は `artifact-jsonl-validation.md` に記録し、fake/partial/late flags および duplicate/missing/stale delivery が false であることを確認した。
- lane 27 prek all-files は最終的に exit 0。初回/2回目は `.exit` metadata 末尾 newline の end-of-file-fixer 正規化による files-modified failure であり、raw log を `lane27-prek-disposition.md` と ledger に残す。
- lane 24 が lease 外 `evidence/sv101/pc-c4-l1-rt-contract-*.json` を再生成した場合は current evidence に混入させず restore する。詳細は `out-of-lease-artifact-disposition.md`。
- stale SHA chain は `evidence-sha-chain.md`、旧 S1 lane log を再利用しない理由は `stale-s1-artifact-disposition.md` に記録する。
- docs index (`docs/**/README.md`) は coordinator 管轄のためこの worker では編集しない。
