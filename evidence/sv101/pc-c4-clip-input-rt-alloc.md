# PC-C4 clip input RT allocation diagnosis evidence

- 対象: `fix/101-clip-input-rt-alloc` / base `origin/main` `4d0ce65ecb9efef5ea58b7d73df207cacf598461`
- OS: Windows
- ruviform resolved revision: `36867defc8db395768ddf397bfe746466dcb8542`(据置)
- 対象 slice: Issue #101 partial。Issue close ではない。

## root cause 判定

**synvelis 所有**。修正前の `ClipPlayer` は RT fill paths(`fill_window`、加えて `probe_one`/`drain_inflight`)で `Vec<&mut [f32]>` を毎回 heap allocation し、drop 時に deallocation していた。

低レイヤ診断 test `crates/synvelis-player/tests/clip_input_rt.rs` は production import/prefetch/ClipPlayer/RtRuntime を使い、producer/decode を測定前に充填した状態で RT consumer だけを測定した。修正前は measured 16 blocks で:

```text
allocations=16
deallocations=16
reallocations=0
bytes_allocated=512
bytes_deallocated=512
```

1 block あたり allocation/deallocation 1 回、32 bytes。stereo の `Vec<&mut [f32]>`(fat pointer 2 本)と一致し、先行 L1 evidence の 24 measured blocks / 24 allocations と同じ性質である。ruviform `PrefetchConsumer::fill` 側ではなく、synvelis `ClipPlayer` が view vector を所有していた点が violated contract の boundary である。

## 修正

`ClipPlayer` に固定容量 inline array `[&mut [f32]; MAX_FILL_CHANNELS]` を構築する `fill_views` を導入し、3 か所の RT fill paths で heap `Vec` を使わないようにした。channel 数 prefix のみを `PrefetchConsumer::fill` へ渡す。channels 上限は upstream speaker-mask `u32` bit 数で constructor が fail-fast に検査する。

## 測定境界

含む:

- production `ClipPlayer` prefetched media input feeding
- `RoutingEngine` RT process pump
- plugin node control consumption / due parameter event dispatch
- host caller thread 上の L1 submit/result leg
- routing activation observation

含まない:

- media decode / prefetch producer pumping(upstream contract 上 non-RT、測定前に充填)
- artifact staging / child spawn / project composition / report drain / evidence writing / test PCM capture allocation

`pc_c4_l1_rt_contract` は constant stereo clip(32,768 frames)を配置し、unpaced 64-block run の末尾 24 blocks を測定する。prefetch ring は 80 blocks の test fixture geometry で、run 全体を producer pump なしで clip-fed に保つ。production `ClipPlayer` RT path や RT 契約は変更しない。

## 結果

| 対象 | measured blocks | allocations | deallocations | reallocations | PCM presence | result |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| low-level ClipPlayer RT regression | 16 | 0 | 0 | 0 | finite/nonzero output, underrun=0 | Pass |
| L1 VST3 clip-fed contract | 24 | 0 | 0 | 0 | non-silent 24 / silent 0 | Pass |
| L1 CLAP clip-fed contract | 24 | 0 | 0 | 0 | non-silent 24 / silent 0 | Pass |

machine-readable evidence:

- `evidence/sv101/pc-c4-clip-input-rt-alloc.json`
- `evidence/sv101/pc-c4-l1-rt-contract-vst3.json` (`schema=pc-c4-l1-rt-contract/v2`)
- `evidence/sv101/pc-c4-l1-rt-contract-clap.json` (`schema=pc-c4-l1-rt-contract/v2`)

## 実行済み canonical verification

| command | exit | result | note |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 0 | Pass | Orca long-path worktree では Windows `os error 206` が環境起因で発生するため、同一 working-tree diff を適用した short-path detached worktree `G:/sv101c` で canonical command を実行。rustfmt diff なし |
| `mise run check synvelis-player` | 0 | Pass | |
| `mise run lint synvelis-player` | 0 | Pass | |
| `mise run test synvelis-player` | 0 | Pass | ignored artifact-dependent tests は lane 既定どおり NotRun |
| `mise run check synvelis-app` | 0 | Pass | |
| `mise run lint synvelis-app` | 0 | Pass | |
| `mise run test synvelis-app` | 0 | Pass | |
| `mise run test-pc-c4-l1` | 0 | Pass | VST3/CLAP real ABI binding、typed rejects、clip-fed RT contract を含む |
| `mise run test-rt` | 0 | Pass | |
| `mise run check-headless-deps` | 0 | Pass | |
| `mise run check-ruviform-rev` | 0 | Pass | 初回は gitignored generated `ui/vendor/ruviform` の stale REV を検出。pin は変更せず `mise run sync-ui-deps` で lockfile pin `36867def` へ再同期後 Pass |

local validation は変更範囲の検証であり、merge 後 main SHA に対する CI が統合検証である。

## 残件

- media producer/decode 側は upstream contract 上 non-RT であり、この slice の RT consumer allocation-free 証明には含めない。ruviform 変更は行わない。
- PCM gain oracle は unpaced L1 measurement の legitimate late-result passthrough により claim しない。control delivery oracle は paced control ledger `Dispatched` で確認済み。
- offline parity、read-only/dynamic removal、GUI、cross-consumer、loop/seek matrix、docs index 同期は後続。
