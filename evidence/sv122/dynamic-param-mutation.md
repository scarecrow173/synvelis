# CTL-02 接続後のパラメータ変更

Windows x64 (NT 10.0.26300.0)。検証対象のコードは `33d798ad4f4f72db493f06e156c0c90ce1145bc1`、Synvelis の base は `c1d7e978f3217c63136ec31e5e654c3590ed278d`。Ruviform の resolved SHA は `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。`git ls-remote` が返した Ruviform `main` の先端と [PR 1117](https://github.com/scarecrow173/ruviform/pull/1117) の merge SHA が一致した。upstream の Windows 証跡は local-only で、merge SHA の CI は `NotRun`。

## PCM と拒否

| 行 | CLAP | VST3 fixture fault injection | 観測 |
|---|---|---|---|
| A 基準 | Pass | Pass | 世代・revision は `1/1`、左 gain 1.5、右 gain 1.25 |
| N1/N2、A → B | Pass | Pass | 旧 token は `ParamRemoved`、同名 ID 2 を駆動した左 gain 2.0 は不変 |
| N3、B → C | Pass | Pass | 旧 token は `CapabilityGenerationMismatch`、左 gain 2.0 は不変 |
| N4 | Pass | Pass | 同じインスタンスで世代 `3` の新しい token のみ ID 1 を駆動し、左 gain 2.5 |
| N5、未列挙 ID 99 | Pass | Pass | `UnknownParam`、左 gain 2.5 は不変 |
| N5、raw plan の `NoTokenForParam` | NotRun | NotRun | Stable Parameter の入口で拒否し、raw ID だけを含む plan は生成しない。consumer 直接注入の headless 判定は末尾の追補を参照 |

左右に別インスタンスの音声を通し、fallback を除いた実処理 PCM を比較した。右 gain は 1.25 のままで、拒否値および A/B 間の誤配信に対応する dispatch 観測は 0 件。失敗した scan が旧 token と待機書き込みを残さないことは `ctl_02` の host fixture で別に検証した。CLAP の active scan は既存どおり `PluginFailed` であり、停止・非アクティブ化した scan の成功とは区別する。[生データ](dynamic-param-mutation.jsonl) に fixture SHA と各行の PCM ブロック数を記録した。

VST3 標準の動的追加・削除は `Unsupported`、CLAP の upstream capability 昇格は対象外。RT direct proof、GUI/Save/Undo/Automation、Channel mismatch、Realtime/Offline parity、2Window、AudioLens、PC-C6/SF-06、output Reported と 3OS の製品最終受入は `NotRun`。ローカル検証は変更範囲の証拠であり、統合判定には merge 後の対象 SHA の CI が必要。

## 実行記録

| Windows x64 の正規コマンド | Exit | 結果 |
|---|---:|---|
| `mise run sync-ui-deps` | 0 | Pass、vendor を lock SHA に同期 |
| `mise run check-ruviform-rev` | 0 | Pass、36 source 行と vendor REV が一致 |
| `mise run fmt-check` | 1 | Fail、Windows の引数長制限 (`os error 206`) |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player --test ctl_02` | 0 | Pass、4 件 |
| `mise run test synvelis-player` | 0 | Pass |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass |
| `mise run test-pc-c4-l1` | 0 | Pass、実 ABI 3 lane 各 2 件 |
| `mise run test-tim03-l1` | 0 | Pass、2 件 |

補助証拠（canonical = mise）: `mise exec -- cargo fmt -p synvelis-app -p synvelis-player -- --check` は exit 0。`mise exec -- cargo update -p ruviform-plugin-host --precise c6d87d19167aa56f23d9eaa56f02e85f2faf1fa7` は exit 0、更新は Ruviform source SHA のみ。PC-C4 の実行が生成した `evidence/sv101/` 2 ファイルは作業前の内容に戻した。Runtime Verification は表の PC-C4 と CTL-02 の範囲で Pass、Formal Verification は NotRun。

## 追補: consumer 直接 raw plan 注入（headless fixture）

`unstamped_install_plan_delivers_unvalidated_param_ids`（`crates/synvelis-player/tests/ctl_02.rs`）で、NotRun だった consumer 側の直接注入を実施した。`RoutingEngine::take_processor_control` が vend する `PluginNodeControl` に対し、`ParamTargetTable`/`ParameterTargetId` を経由しない unstamped `install_plan` で、列挙済み `ParamId(7)` と未列挙 `ParamId(99)` の `ParamValue` を同一 plan に載せて注入した。

観測: `Play` を先に stage した上で plan install は `Applied`（receipt: frame 256、`plan_generation` 1）。`Playing` span 上で token・ capability・ target のいずれの検査もなく、**両 raw ID が plugin に配信された**。これは upstream が文書化した legacy semantic であり、synvelis の production 経路はこの seam を param write に使わない（mint はすべて `ParamDispatch` 経由で `resolve_write` 済み target のみ `ParamValue` を生成し、capability stamp ありの plan は `validate_plan`/`install_validated_plan` を通る）。唯一残る gate は transport state であり、`ParamDispatch::dispatch` が install 前に `Play` を stage するのはこのためである。stamped 経路の `NoTokenForParam` は `ParamDispatch` の公開 API から token なし `ParamValue` plan を構成できないため、synvelis 側では到達不能である。実 ABI（CLAP/VST3）lane での同注入は `NotRun` のまま。

### 追補の検証記録（実施 head に束縛）

上記の「実行記録」表は本追補より前の slice（base `c1d7e978`、Ruviform `c6d87d19`）当時の記録であり、当時の `fmt-check` exit 1・`ctl_02` 4 件はその head の結果である。本追補の検証は以下の head で 2026-12-10 に実施した。実施 head `286f0f5391369b74ca683026cfea67075617b661`（`test(ctl-02): pin consumer raw-plan injection boundary`）は code 内容が final head と同一であり、本 evidence 更新 commit は docs/log artifact の追加のみで code を変更しない。

| コマンド | Exit | 結果 | raw log (SHA-256) |
|---|---:|---|---|
| `mise run fmt-check` | 0 | Pass | `raw-plan-injection/fmt-check.log` `c551ddb360faae452a34451231cf996b3a7208f4c559189062aeebbb08b3a6bf` |
| `mise run check synvelis-player` | 0 | Pass | `raw-plan-injection/check.log` `d637e31e7af47bc5e7f624c4fa4bb60019322c19e82ccecc7af88453488abd43` |
| `mise run lint synvelis-player` | 0 | Pass | `raw-plan-injection/lint.log` `8d56b7104141c9871550ad1f0c55f00acdf35635456651445aa06ad913be9a22` |
| `mise run test synvelis-player` | 0 | Pass（`ctl_02` 5/5 を含む全 suite） | `raw-plan-injection/test.log` `d333ed149c1ed409b426a06f8425c09ef32000ee1604dc7450b010ea5133a557` |

raw log は `evidence/sv122/raw-plan-injection/` に保存し、SHA-256 は上表の値である。`test-rt` は RT/routing src 未変更のため未実施（`mise run test-rt` で再現可能）。実 ABI（CLAP/VST3）での同注入、GUI-L2、EXT-L3、OS-L1、AudioLens は `NotRun` のまま維持する。
