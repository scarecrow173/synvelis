# sv28 ruviform pin 29ee7958 fixture impact

- 記録日: 2026-12-04
- target ruviform SHA: `29ee79587b4c80327e7a6532722a7a519a976c52`
- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）

## bus enumeration fixture

ruviform #1020 commit `5580032b9f59c159c2ad5f5fae316cfb280727bc` は before rev `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` の ancestor である。したがって `Plugin::buses` / `ErasedPlugin::buses` の `Option<&[BusDescriptor]>` 化は本 range の新規差分ではない。

task spec に列挙された 36 件の test fixture を補助 script で確認した結果は次のとおりである。

| 項目 | 件数 |
| --- | ---: |
| leased fixture file | 36 |
| missing file | 0 |
| 旧 signature `fn buses(&self) -> &[BusDescriptor]` | 0 |
| 現行 signature `fn buses(&self) -> Option<&[BusDescriptor]>` | 36 |

declared table を意図する fixture は既に `Some(&BUSES)` 等を返し、bus table unavailable を意味する fixture は `None`/default を維持している。本 slice では test fixture source を編集しなかった。

## upstream test plugin / L1 fixture の range 差分

- `cb7d2802` (#1127): attach note-off oracle を L1 output-loss contract に整合させる。late completion が stale discard される場合に、最初の可観測 block を note-on block とみなす誤った前提を除く。
- `bc31a492` (#1139): delivery 欠損を submit-side backpressure、late discard、starvation へ分類する upstream oracle を追加する。
- `b9c55eb2` (#1133) / `629e26a3` (#1138): process outcome observability と endpoint detach receipt を追加する。いずれも additive で、synvelis の現行 consumer code からの利用は 0 件である。

これらは synvelis が build する test fixture artifact の振る舞いに影響し得るため、dedicated lane `mise run test-tim03-l1` と workspace test で非回帰を確認する。wire versionは before/candidate とも 13 で、runner/test fixture/host は同一 lockfile から build される。

## 採用しない新規 API

`ProcessOutcomeReport`、`EndpointDetachToken`、`EndpointDetachReceipt`、rf#1118 diagnostic probes、upstream SysVAD comparison tooling は本 slice では採用しない。pin 追従に必要な compile 適応を超える consumer 機能化ではなく、後続候補として記録する。
