# evidence/sv928 — terminal output non-finite PCM policy（synvelis#928）

## 対象リビジョン

- Synvelis base SHA: `fca1d60c2793c99255b8db7966029e840461d8e8`
  （最終 PR head は PR 本文の検証記録を参照）
- ruviform resolved SHA: `50a7ee9ba2c13e1f3a2da92a9cb29f4b4dd9eaca`
  （`mise run check-ruviform-rev`: 36 lockfile sources・lockfile-primary・REV match）
- OS/Arch/OS版: Windows 11 Pro 10.0.26300.10248 x86_64
- Rust: 1.99.1 (`58cf8f9c3 2026-10-13`)

## 製品 policy の決定

決定文書: `docs/adr/syn-sv928-terminal-nonfinite-pcm-output-policy.md`

- realtime playback graph では master output chain と device sink の間に
  terminal non-finite policy node を 1 箇所だけ置く。
- 製品既定は `NonFinitePolicy::Replace` + positive zero (`+0.0`)。
  NaN、positive infinity、negative infinity の sample のみを置き換え、
  finite な隣接 sample は変更しない。
- frame は落とさず、device へ渡す frame 数、engine cursor、再生位置は
  進み続ける。transport は停止・seek・retry しない。
- substituted output は underrun/xrun ではない。underrun/xrun 診断は
  既存 RT status/xrun 計測に残る。
- terminal seam の後段に DSP はなく、upstream node は seam 到達前に
  process 済みである。substitution は upstream DSP state の巻き戻しや
  修復ではなく、device boundary への non-finite 伝播防止である。
- notification は bounded ring。ring full と retired generation の
  undrained record は drop し、counter で観測する。event の `first_frame`
  は seek/generation swap で巻き戻らない continuous output-stream frame。
- offline render lowering は terminal device policy node を含まない。

## 独立 oracle case

Oracle は `crates/synvelis-player/tests/nonfinite_output.rs` が独立に
有限 sample の期待値を計算し、stateful generator の process 回数で
upstream DSP state advance を観測する。session adapter 配線は
`crates/synvelis-app/tests/sf03_session_engine.rs` で確認する。

| Case | 内容 | 要求状態 | 実行結果 | 環境/保証 |
| --- | --- | --- | --- | --- |
| NF-01 | 既定 Replace。NaN/+Inf/-Inf が `+0.0`、finite 隣接 sample bit-exact、frame 数 8、cursor 8、 affected/substituted 3、first event NaN、upstream process 1 回 | Required | Pass | deterministic headless / Example Tested |
| NF-02 | 非既定 Reject。block 全体が predetermined positive-zero silence、frame 数/cursor 維持、rejected block 1、upstream process 1 回 | Required | Pass | deterministic headless / Example Tested |
| NF-03 | 非既定 Propagate。NaN/+Inf/-Inf と finite 隣接 sample がそのまま出力され、比較用 policy の意味を固定 | Required | Pass | deterministic headless / Example Tested |
| NF-04 | capacity 1 ring で 3 affected block。1 record drain、2 record drop counter、PCM/frame/cursor は loss に影響されない | Required | Pass | deterministic headless / Example Tested |
| NF-05 | non-finite replacement と capacity 0 を engine construction時に reject。RT callback 開始前に設定を固定 | Required | Pass | deterministic headless / Example Tested |
| NF-06 | offline render lowering には terminal device policy node がない | Required | Pass | deterministic headless / Example Tested |
| NF-RT-01 | callback 相当の `rt.process` と boundary output readback を `assert_no_alloc` 内で実行し、出力 finite・counter進行を確認。RT 経路は atomic と non-blocking `try_push` のみで lock/I/O/文字列整形を持たない | Required | Pass | deterministic RT contract / Example Tested |
| APP-01 | session adapter 経由で `non_finite_stats` / `drain_non_finite_events` に到達できる | Required | Pass | deterministic headless / Example Tested |

## 検証結果

| Lane | 結果 |
| --- | --- |
| `mise run fmt-check` | Pass |
| `mise run sync-ui-deps` | Pass |
| `mise run check synvelis-player` | Pass |
| `mise run lint synvelis-player` | Pass |
| `mise run test synvelis-player` | Pass（`nonfinite_output` 7/7 を含む） |
| `mise run test-rt` | Pass |
| `mise run check-ruviform-rev` | Pass（`50a7ee9ba2c13e1f3a2da92a9cb29f4b4dd9eaca`、36 sources、REV match） |
| `mise run check synvelis-app` | Pass |
| `mise run lint synvelis-app` | Pass |
| `mise run test synvelis-app` | Pass |
| `mise run check synvelis-render` | Pass |
| `mise run lint synvelis-render` | Pass |
| `mise run test synvelis-render` | Pass |

`fmt-check` は Windows の `cargo fmt --all` が rustfmt へ全 target path を
1 command line で渡し、32,767 文字上限を超えて os error 206 となる既知
制限に抵触したため、同等の target root を cargo metadata から読み、
bounded batch で rustfmt へ渡す `tools/cargo-fmt-batch.mjs` を mise task
から呼ぶ形に修正した。batch は edition ごとに分かれ、format/check の意味は
`cargo fmt --all` / `--check` と同じである。

## NotRun / Unsupported

- macOS/Linux OS-L1: NotRun。本 worker は Windows x86_64 環境のみ。
  変更は portable Rust/headless contract であり、3OS 判定は対象 SHA の CI 証拠で確認する。
- EXT-L3 external consumer/real device: NotRun。本 slice の acceptance は
  headless playback graph/device-output boundary の independent oracle であり、
  外部 consumer や実 audio device を必要としない。実 device timing、OS mixer、
  外部ハードウェア挙動は本証拠の対象外。
