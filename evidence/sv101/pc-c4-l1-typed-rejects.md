# PC-C4 L1 typed reject matrix — verification record

- 実行日時: 2026-11-29 (Windows)
- base main: `66dfcca2` (`test(library): rt_cache allocation計測を thread-local 化する (#717)`)
- ブランチ: `feat/101-pc-c4-l1-typed-rejects`
- machine-readable evidence: `evidence/sv101/pc_c4_l1_typed_rejects.jsonl`
- canonical lane: `mise run test-pc-c4-l1`（runner build、既存 real ABI binding 2 tests、typed rejects 2 tests）

## 結果サマリ

`mise run test-pc-c4-l1` は exit 0。typed reject test は VST3/CLAP とも passし、各 format 16 cases 中 15 Pass / 1 Unsupported。fake fixture `pc_c4_binding.rs` の語彙と照合した実測は JSONL の `fake_oracle` / `observed_status` を参照。

両 format で実測した主な typed reject:

- `DispatchError::FrameBaseMismatch`（48000/1 と 44100/1）
- foreign instance record: `BindingError::TargetNotBound`
- forged instance pin / rebind old record: `BindingError::InstanceMismatch`
- capability/graph generation drift: `BindingError::CapabilityGeneration` / `GraphGeneration`
- defunct record: `BindingError::BindingDefunct`
- event param mismatch: `param_mismatch`
- static catalog absence: `BindingError::ParamRemoved`
- unsupported means `Immediate`: `param_unsupported_means`
- real L1 node queue full: `BindingError::Dispatch(DispatchError::QueueFull)`
- stale control plan: `BindingError::PlanStale`

positive isolation oracle は、same raw `ParamId(0)` を持つ独立 target A/B を使用。correct A normalized 0.25（plain gain 0.5）と correct B normalized 0.375（plain gain 0.75）だけが観測され、reject normalized 0.66 や cross-target value の ledger observation は 0 件。PCM は unity gain を先に、half gain を後に観測し、reject gain 1.32 相当は 0 sample。rebind では新しい persisted/stable instance id が発行され、旧 record は新 instance session で `InstanceMismatch`。

## Unsupported / boundary

- read-only capability: `test_gain` は read-only parameter を公開しないため Unsupported。catalog を捏造していない。Pass に転用しない。
- dynamic post-attach parameter removal: pinned host に real parameter re-enumeration API がなく Unsupported。static catalog absence による `ParamRemoved` vocabulary とは区別する。
- automatic control surface 自体の結合証明は本 slice の主張ではない。matrix は production composition が生成した real L1 control handle に対する binding/dispatch contract を検証する。one-shot control は初期 depth-source cycle による production `ControlCycle` failure で consume されず、public `take_processor_control` seam から取得した。
- `DispatchStage::Dispatched` は endpoint acknowledgement ではなく plan×span projection。frame precision は ledger、value/law は PCM oracle。sample-exact PCM timing は主張しない。
- rebind 後の supplemental write は staging acceptance のみで delivery とは呼ばない。

## 検証コマンド

| コマンド | 結果 | exit |
| --- | --- | --- |
| `mise run fmt-check` | Fail（cargo fmt が workspace 全 file を 1 つの rustfmt command line に連結し、Windows os error 206。追加した test file を一時除外しても同じ failure が再現する environmental/infrastructure 制限。`mise exec -- cargo fmt -p synvelis-app -- --check` は exit 0） | 1 |
| `mise run check synvelis-player` | Pass | 0 |
| `mise run lint synvelis-player` | Pass | 0 |
| `mise run test synvelis-player` | Pass | 0 |
| `mise run check synvelis-app` | Pass | 0 |
| `mise run lint synvelis-app` | Pass | 0 |
| `mise run test synvelis-app` | Pass | 0 |
| `mise run test-pc-c4-l1` | Pass（既存 2/2 + typed rejects 2/2） | 0 |
| `mise run test-rt` | Pass | 0 |
| `mise run check-headless-deps` | Pass | 0 |

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA の CI 証拠。docs index は Coordinator が統合時に整備する。
