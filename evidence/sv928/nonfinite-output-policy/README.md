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
入力 bit pattern は NaN=`0x7fc00000`、+Inf=`0x7f800000`、
-Inf=`0xff800000`、substitute positive zero=`0x00000000` であり、
finite 比較は `to_bits` の bit-exact 照合である。

| Case | テスト名 | 期待結果 | 観測結果 | 要求状態 | verdict |
| --- | --- | --- | --- | --- | --- |
| NF-01 | `default_replace_zero_substitutes_nan_and_infinities_at_device_boundary` | 既定 Replace。NaN/+Inf/-Inf の 3 sample が `0x00000000`、finite 隣接 sample bit-exact、8 frames/channel、cursor 8、affected/substituted 3、first event NaN、upstream process 1 回 | 期待どおり。rejected/drop 0、activation Active | Required | Pass |
| NF-02 | `configured_reject_substitutes_whole_block_but_preserves_frames_and_position` | 非既定 Reject。block 全体 16 sample が predetermined positive-zero silence、8 frames/channel、cursor 8、rejected block 1、substituted 0、upstream process 1 回 | 期待どおり。event outcome Rejected | Required | Pass |
| NF-03 | `configured_propagate_preserves_nonfinite_output_for_comparison` | 非既定 Propagate。入力 NaN/+Inf/-Inf bit pattern と finite 隣接 sample が出力へ残り、substituted/rejected 0 | 期待どおり。event outcome Propagated | Required | Pass |
| NF-04 | `bounded_notification_ring_drops_new_records_and_counts_loss` | capacity 1 ring で 3 affected block。1 record drain、2 record drop counter、全出力 finite、24 frames、cursor 24、PCM/frame/cursor は loss に影響されない | 期待どおり。dropped notifications 2 | Required | Pass |
| NF-05 | `invalid_nonfinite_configuration_is_rejected_before_rt_starts` | non-finite replacement と capacity 0 を engine construction時に reject。RT callback 開始前に設定を固定 | 期待どおり。両方の construction が error | Required | Pass |
| NF-06 | `offline_render_lowering_does_not_include_the_terminal_device_policy` | offline render lowering には terminal device policy node がない | `lowered.nonfinite_output.is_none()` | Required | Pass |
| NF-RT-01 | `rt_nonfinite_boundary_process_does_not_allocate` | 測定窓は warm-up 後の 2 回目 `rt.process(8)` と boundary output readback を囲む `assert_no_alloc` closure。16 sample/block の bounded copy+scan/apply で allocation なく出力 finite、counter 進行 | allocation violation 0、output finite、affected blocks 2、substituted samples 2。RT 経路は atomic と non-blocking `try_push` のみで lock/I/O/文字列整形を持たない | Required | Pass |
| APP-01 | `session_apply_publishes_and_activates` | session adapter 経由で `non_finite_stats` / `drain_non_finite_events` に到達できる | finite fixture で stats default、drain empty。配線到達を確認 | Required | Pass |

policy 適用量は 1 block あたり `frames × channels` の固定上限を持ち、
NF-RT-01 の測定窓では 8 frames × 2 channels = 16 sample。scratch は
prepare 時確保、notification ring は generation ごとの固定 capacity であり、
RT 内で拡張しない。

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
