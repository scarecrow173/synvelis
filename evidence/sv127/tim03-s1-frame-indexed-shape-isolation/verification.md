# TIM-03 S1 frame-indexed shape isolation verification

 measurement head: `33467a9fbaf9c87d16de82ed975a15d04a930d97`（`origin/main` `61567b53b2a76356dc40a881727138a048ba4c54` merge 後、lint 非回帰 commit を含む）。OS は Windows、arch は x86_64。

## rootcause verdict

最初の false layer は production musical transport continuation の musical/media conversion である。ruviform `TempoMap::time_info`（`crates/ruviform-media-core/src/music.rs:1098`、pin `0558d99eb596adfb554f585c0250af0dcf81820b`）が exact beat position を project PPQN480 integer tick へ `Rounding::NearestEven` で投影し、per-call `TransportInfo`（`crates/ruviform-plugin-core/src/transport_bridge.rs:74`）がその quantized position を ABI adapter へ渡す。3000 BPM/48kHz/PPQN480 では 1 tick=2 frame であり、1/99 frame split continuation の block start が half tick に乗ると adapter PPQN960 position は exact frame phase から ±1 ずれる。

両 ABI で conversion exact、same-frame Applied receipts exact、physical split exact、positive `Observed` provenance、fallback/drop/result loss/outcome loss 0 を確認した。delayed interior B1 は 777 expected / 776 observed（early）、B99 は 875 expected / 876 observed（late）、pre-roll 0/1/2 で不変だった。immediate interior B99 は `[299,300]` duplicate、head/immediate control は B99 duplicate を除き exactだった。rounding model の符号は全 mismatch direction と一致する。

## matrix disclosure

`rows-vst3.jsonl` / `rows-clap.jsonl` は各 18 rows、pass 9 / fail 9 / inconclusive 0。skip/ignored/artifact absent は 0。18 rows は click timing immediate/delayed × interior B1/B99/head B0 × pre-roll 0/1/2 の全組合せである。row schema と hypothesis discriminator は `docs/test-specs/tim03-s1-frame-indexed-shape-isolation.md`、解釈は `docs/specs/tim03-s1-frame-indexed-shape-isolation.md`、rootcause 分析は `analysis.md` を参照する。

S1 product exactness lane は両 ABI で Fail のままである。VST3/CLAP とも W100/B1 で observed `[776]` / expected `[777]`。これは shape probe の観測と矛盾しない。shape probe lane exit 0 は product Pass ではなく、production real-ABI matrix と evidence schema の完走だけを意味する。

## upstream relation

upstream `scarecrow173/ruviform#1217` oracle は adapter PPQN960 direct shapeであり、3000 BPM では 1 frame=1 tick なので half-project-tick continuation phaseを踏まない。upstream Passを consumer Passに読み替えない。consumer mismatch は upstream library runtime regression ではなく、PPQN480 project の frame-scale continuationを integer nearest-even tick projectionへ通す contract precision gapとして分類する。

## lane evidence

全 canonical lane の machine-readable ledger は `lane-ledger.jsonl`。raw log/exit は `lane-logs/`。lease指定の S1/check-ruviform-rev log は `evidence/sv127/lane-logs/` にも同期した。`fmt-check` は Windows local で `cargo fmt --all` が semantic checking 前に os error 206 を返したため InfrastructureFailure とし、Pass にしていない。直接 `rustfmt`/`cargo clippy` は補助証拠（canonical = mise）であり、canonical Passの代替にしていない。

## 残件

- click mismatch の恒久 fix は本 slice 非目標なので未実装。
- per-call `TransportInfo`、ring stream cursor、validated tag coverage は upstream private internals であり直接観測できない。fallback/provenance と conversion/rounding evidenceで rootcause は特定できたが、upstream missing observability issue候補として残す。
- `fmt-check` の Windows os error 206 は environment/infrastructure 切り分けが残る。
- docs index は lease外なので同期していない。Coordinator が統合時に整備する。
