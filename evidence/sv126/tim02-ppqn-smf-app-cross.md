# TIM-02 PPQN × SMF app cross-chain 証跡

- Base: `afe8388dcc11d6b41068f7dbff7313780c5415ac`
- 検証対象の実装 head: `05df22e621971d07f2b1fe242ba7903c19b14060`。後続 commit は文書と証跡のみ。PR head は PR 本文に記録する。
- Ruviform resolved rev: `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`
- 環境: Windows `10.0.26300` x86_64、Rust `1.99.1` MSVC、mise `2026.11.2`

## Headless fixture

| Case | 判定 | 観測 |
| --- | --- | --- |
| Exact 960 → 480 | Pass | anchor 3840 → 1920、extent 1920 → 960。再生範囲と source-native データは不変 |
| Exact 960 → 1000 | Pass（負例） | anchor 37 を `invalid_params`（details なし）で拒否。revision、PPQN、clip、source は不変 |
| Round/Floor 960 → 1000 | Pass | anchor 37 → 38、extent 1920 → 2000。source-native データは不変 |
| Save → 未保存編集 → Reload | Pass | 未保存の PPQN 960 を破棄し、保存済み PPQN と clip・source を復元 |
| 明示／省略 export | Pass | 両 chain とも Format 1 / division 480。変更前・変更後・再読込後の出力が一致 |
| 再 import | Pass | 別 source ID を発行。document 全体、tempo 2、CC64 3、track/event 順序、note tuple が一致 |

出力は 97 bytes、SHA-256 `c7c706c8ea58d3f212bafeffca6a0575495986a7bce18b09cb4232db4f519846`。
ConversionReport は event 12、exact 12、rounded 0、max error 0/1、unsupported 空。
省略値の source division 選択は現行契約の観測であり、project PPQN 連動の是非は判定しない。

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows `os error 206` で aggregate の整形比較に到達せず。変更前 base でも再現 |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass。初回 Clippy `too_many_lines` を assertion の分離で解消 |
| `mise run test synvelis-app` | 0 | Pass。515 passed / 0 failed、新規 2 件を含む。32 ignored は NotRun |
| `mise run test-rt` | 0 | Pass。`rt_` フィルターで 179 passed / 0 failed。10 ignored は NotRun |
| `mise run check-app-native` | 0 | Pass。`native` 全ターゲットの型チェック |
| `mise run lint-app-native` | 0 | Pass。`native` 全ターゲットの Clippy、warnings denied |

native の両レーンで既存依存 `proc-macro-error2 v2.0.1` の将来互換性警告が出た。抑制していない。

補助証拠（canonical = mise）: `mise exec -- cargo test --locked -p synvelis-app
--test tim02_ppqn_smf_app -- --show-output` は exit 0、2 件 Pass。
変更 Rust ファイルのみの `mise exec -- rustfmt --check --edition 2024
crates/synvelis-app/tests/tim02_ppqn_smf_app.rs` も exit 0。
workspace `fmt-check` の代替とはしない。

## 非対象と残件

Windows 仮想 WinMM → 本番 timestamp/host → Test Instrument、GUI-L2/EXT-L3、
RT/Offline MIDI 配送順序、AudioLens f64、対象 SHA の 3 OS CI、形式的証明、
製品最終受入は NotRun。macOS/Linux の OS MIDI backend と SMPTE/Format 2/MIDI 2.0 は
既存 capability 契約上 Unsupported であり、未実施の Windows L3 とは区別する。
Format 0 は既存 op テストの対象だが、本横断 fixture には含めない。
統合検証には merge 後の対象 SHA で既存 CI の証拠が必要。
