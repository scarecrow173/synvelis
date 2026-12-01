# Ruviform 4ad7e1e1 差分調査

補助証拠（canonical = mise）。`git log --reverse` と `git diff --stat` / `--name-status` で対象 range を調べた。9 commits、60 files。上流の `ui/`、`Cargo.toml`（全 crate）、`Cargo.lock` に差分なし。

| Commit | 契約・挙動の差分 | Synvelis での扱い |
| --- | --- | --- |
| `111605bb` | Created での negative capture 証跡 | 既存の品質を昇格しない |
| `91e78980` | wire v13。`GetParameterSnapshot`、`ReenumerateParameters`、`Reply::ParameterSnapshot`、capability bit `0x8` | 同一 lock の host/runner 互換性のみ判定 |
| `67895b6c` | content gap zero-fill を capture frame 単位に変更。allocation 時だけ block alignment で byte 範囲に変換 | driver は本成果物に含めない。製品での xrun 件数や endpoint 受入には転用しない |
| `f364f3f1` | Initialized の positive capture 証跡 | state-capture quality を変更しない |
| `6d1a121a` | bridge に generation 付き token、validated plan と typed reject を追加 | production は既存 static binding。PC-C4 を非回帰判定に使う |
| `54cdc796` | upstream xrun matrix を実測 verdict と同期 | upstream driver/test harness 証跡。製品の仮想 endpoint 実走は別途必要 |
| `c3f1eee2` | CLAP/VST3 adapter の live scan を host snapshot に接続 | dynamic re-enumeration consumer API は採用しない |
| `ffc2aecb` | rf#1072 の coordinated capture の受入範囲を明記 | SV#128 の未解決条件を解除しない |
| `4ad7e1e1` | `test_dynamic_params` が各 ABI に 1 クラス追加。RFDP v1 の状態復元でレイアウトを切り替える | fixture 列挙面への影響だけを扱う。動的パラメーターの製品保証には使わない |

`mise exec -- cargo tree --workspace --locked --edges normal,build,dev,features` では `plugin-core/host/export`、`audio-plugin-bridge`、`plugin-vst3/clap`（`host`）、両 test fixture と交差する。`synvelis-player` と `synvelis-app` は host/bridge を利用し、`synvelis-plugin-test-l1-runner` は export と両 ABI host を利用する。`audio-device` の差分は upstream の `virtual_endpoint` テストであり、driver/harness は Cargo 依存グラフ外。Synvelis `crates/` に snapshot コマンドや `bind_with_capability` の呼び出しはない。
