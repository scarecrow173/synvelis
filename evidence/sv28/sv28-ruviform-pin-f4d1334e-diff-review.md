# sv28 ruviform pin f4d1334e diff review

- 記録日: 2026-11-30
- before pin: `36867defc8db395768ddf397bfe746466dcb8542`
- after pin / freeze target: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- freeze 方法: Worker 開始時に `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` を実行し、返り値が target full SHA と一致することを確認した。
- synvelis base: `ba8d0984ff0d36d75fc289816c8944ae6d05a7e2`（`git rev-parse origin/main` と `git ls-remote origin refs/heads/main` が一致）
- open PR: `gh pr list --repo scarecrow173/synvelis --state open` は `[]`
- branch collision: remote `refs/heads/chore/28-ruviform-pin-f4d1334e` は `git ls-remote` で確認できなかった。
- 調査対象: sibling `G:/repositry/audio-products/ruviform` の read-only git object。ruviform 側 worktree には書き込まなかった。

## range の再計算

`36867defc8db395768ddf397bfe746466dcb8542..f4d1334ef22af7b9781b27166c763512e8b1f44c` は線形 13 commits だった。

| commit | 分類 |
| --- | --- |
| `7cc2f843` test(plugin): verify offline render program digests at runtime (Refs #1071) (#1087) | rf#1071 offline render runtime verification / evidence |
| `c6cee58f` test(plugin): add real-time expiry evidence for coordinated capture (#1088) | rf#1072 coordinated capture expiry negative evidence |
| `836c9add` test(plugin): add echo-mismatch capture fixture evidence (#1091) | rf#1072 capture echo-mismatch negative fixture evidence |
| `8fcaa773` test(audio): xrun allocation-mode diagnostics (#1092) | rf#1009 xrun allocation-mode diagnostics / virtual audio driver evidence |
| `d8b0d334` feat(plugin): host provenance queryによるoffline attestation強化 (Refs #1071) (#1093) | rf#1071 host provenance query / wire v12 / adapter provenance |
| `456ff18f` docs(plugin): define post-attach parameter re-enumeration contract (#1094) | rf#1090 post-attach parameter re-enumeration contract docs |
| `b2c88e29` docs: index rf1090 post-attach parameter contract records (#1096) | upstream docs index |
| `9931eb79` test(plugin): VST3/CLAP test_gain に read-only parameter fixture を追加 (Refs #1089) (#1095) | rf#1089 ReadOnlyMeter fixture |
| `85a53977` docs: index rf1089 read-only parameter fixture records (#1097) | upstream docs index |
| `cd2c0011` docs(audio): non-notification capture xrun contract の調査・設計確定 (Refs #1009) (#1098) | rf#1009 non-notification capture xrun design docs |
| `15c48c81` docs(plugin): Created boundaryのcapture契約を確定 (Refs #1072) (#1099) | rf#1072 Created boundary contract / docs |
| `121b4f7c` docs: index non-notification xrun design (#1101) | upstream docs index |
| `f4d1334e` feat(plugin): ParameterSnapshot語彙を追加 (Refs #1090) (#1100) | rf#1090 ParameterSnapshot vocabulary implementation |

## diff の外形

- 全 tree: 150 files changed, 27,059 insertions, 1,927 deletions。大半は upstream evidence/docs。
- `crates/`: 37 files changed, 6,152 insertions, 416 deletions。
- `ui/`: diff なし。
- upstream root `Cargo.toml` / `Cargo.lock`: diff なし。
- `crates/` diff で削除された `pub` 行は `pub use descriptor::{PluginDescriptor, PluginDescriptorView};` と `pub const WIRE_VERSION: u16 = 11;` のみ。前者は複数行 re-export への再編で `PluginDescriptor` の公開消失ではなく、後者は wire v12 への意図的 protocol bump。
- 追加された公開面には `PluginProvenance`/`ProvenanceField`/`PluginArtifactIdentity`/`OwnedPluginDescriptor`、`Command::QueryProvenance`/`Reply::Provenance`/`WIRE_CAPABILITY_PROVENANCE`、`ParameterSnapshot`/`ParameterGenerationTracker` などがある。`PluginFactory::adapter_load_provenance` は default `None` を持つ additive hook であり、既存 implementor の compile を直接破壊する形ではない。

## Synvelis dependency tree との交差

Synvelis は `ruviform-plugin-core`、`ruviform-plugin-host`、`ruviform-plugin-export`、`ruviform-audio-plugin-bridge`、VST3/CLAP host adapter、VST3/CLAP test fixture cdylib を直接または dev dependency として利用する。したがって、wire v12、fixture parameter surface、state capture contract、xrun diagnostics、ParameterSnapshot vocabulary はすべて dependency tree 上の影響範囲に入る。`ruviform-ui*` の Rust/TS 配布差分はないため、UI 側は vendor rev の同一性確認に留まる。

## upstream 項目ごとの採否と consumer 影響

| 項目 | upstream 内容 | 本 slice の採否 | consumer 影響と証拠転用可否 |
| --- | --- | --- | --- |
| rf#1071 / PR #1087 | offline render program digests の runtime verification と outcome evidence を強化 | 採用しない | Synvelis の offline seam へ接続しない。`OfflineRenderSupport::Unknown` 維持の確認材料には使えるが、real ABI Verified evidence や sv#128 unblock の根拠には使わない。 |
| rf#1072 / PR #1088 | coordinated capture agreement token expiry の negative evidence | 採用しない | token/capability を consumer adapter へ接続しない。negative fixture の意味は byte-only capture quality を `Coordinated` へ昇格しない根拠として記録できる。positive pass-through 証拠には転用しない。 |
| rf#1072 / PR #1091 | capture payload/echo mismatch の negative fixture evidence | 採用しない | agreement 非採用を維持する分類材料。acceptance 完了や capability 採用の証拠にはしない。 |
| rf#1009 / PR #1092 | xrun allocation-mode diagnostics、virtual-audio-driver `Invoke-XrunCases.ps1`、driver trace evidence | 採用しない（影響分類のみ） | Synvelis endpoint acceptance、regression count zero、provisioned 実走証拠へ転用しない。synvelis#115 等の owner Issue gate に残す。 |
| rf#1071 / PR #1093 | `PluginProvenance`/`ProvenanceField`/`PluginArtifactIdentity`、wire `QueryProvenance`、wire v12、host command/reply、VST3/CLAP host/test fixture 更新 | consumer API は採用しない | compile/test 非回帰と、runner/fixture/host が同一 locked graph では wire v12 mismatch とならないことだけを確認する。provenance 取得、attestation 強化、registry/discovery 接続は後続 Issue。 |
| rf#1090 / PR #1094 | post-attach parameter re-enumeration contract docs | contract 分類のみ | dynamic re-enumeration の consumer implementation は行わない。wire/host/adapter/fixture の後続条件は owner Issue に残す。 |
| rf#1090 / PR #1096 | upstream docs index 更新 | 対象外 | Synvelis docs index には触れない。upstream 文書の所在として記録する。 |
| rf#1089 / PR #1095 | VST3/CLAP `test_gain` に `ReadOnlyMeter`/`ParamFlags::READONLY` を追加。CLAP params count は 1→2、VST3 も primary + readonly extras | fixture 影響として分類 | 既存 static catalog/L1/real ABI binding への非回帰を実測する。readonly typed reject の製品証拠化や parameter authority 実装は sv#101/#122 に残す。 |
| rf#1089 / PR #1097 | upstream docs index 更新 | 対象外 | Synvelis docs index には触れない。upstream evidence の所在として記録する。 |
| rf#1009 / PR #1098 | non-notification capture xrun contract の調査・設計 docs | 採用しない（影響分類のみ） | endpoint acceptance や xrun 実走 Pass へ転用しない。後続の owner gate に残す。 |
| rf#1072 / PR #1099 | Created boundary での capture 契約を docs/comment に確定 | 採用しない（契約分類のみ） | `Created` が stable でも real ABI positive evidence は `Initialized`/`Activated` に scope される、という upstream 契約を記録する。consumer capture quality 昇格には使わない。 |
| rf#1090 / PR #1100 | `ParameterSnapshot`、`CapabilityGeneration`、lineage/tombstone、publication/scan vocabulary | consumer implementation は採用しない | additive vocabulary であり、既存 static catalog 契約を勝手に dynamic re-enumeration 対応へ拡張しない。compile 非回帰だけ確認する。 |

## rf#281 consumer oracle wiring の扱い

target range の commit subject/body には rf#281 や consumer-verify exact tuple の後続統合を示す記述はなかった。したがって、この slice で consumer-verify exact candidate run、cross-consumer tuple、AudioLens pin を進めた事実はない。これらは Coordinator 側 gate に残り、partial progress を Pass と書かない。

## wire v12 の境界

wire v11→v12 は `QueryProvenance` と provenance capability bit を追加する additive protocol bump だが、host/runner の双方が同じ `WIRE_VERSION` を要求するため revision mismatch では handshake が失敗する。Synvelis の test-only runner と fixture cdylib はどちらも Cargo.lock の同一 ruviform revision から build される必要がある。この slice では `mise run test-tim04-real-abi` と `mise run test-tim04-l1` で、dedicated mise task が fixture/runner を build して実走することを確認する。`QueryProvenance` 自体の consumer 採用や provenance の製品化は行わない。

## read-only fixture の初期リスク

rf#1089 により `test_gain` の public fixture surface は Gain だけではなくなる。Synvelis には「test_gain exposes only AUTOMATABLE Gain and no read-only parameter」という趣旨の既存 L1 typed-reject 表現があるため、artifact-dependent lane で失敗が出た場合は pin 起因の consumer-visible fixture contract 変更として切り分ける。失敗を隠して採用せず、必要 owner は sv#101/#122 を優先候補として記録する。

## 判断

pin 自体は additive API と fixture surface 変更が中心で、公開 `pub` item の削除は確認されなかった。consumer の新機能採用は不要だが、wire v12 の同一 locked graph 動作と read-only fixture による既存 test expectation の非回帰は実走で確認する必要がある。canonical lane は 21/21 exit 0 で、wire v12 mismatch や compile/test failure は観測されなかった。PC-C4 lane の pass は static catalog 非回帰であり、readonly typed reject real-fixture evidence へ読み替えない。最終記録は `sv28-ruviform-pin-f4d1334e-validation-summary.md` と `sv28-ruviform-pin-f4d1334e-fixture-impact.md` を正とする。
