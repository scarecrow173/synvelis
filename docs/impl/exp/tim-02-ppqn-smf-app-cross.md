# TIM-02 PPQN × SMF app cross-chain 実行記録

1. `origin/main` で前提 PR `235`、`310`、`345`、`351`、`747`、`225`、`358`、`624`
   の取り込みを確認し、既存 project golden と app op の責務を切り分けた。
2. anchor 37 を選んだ。960 → 1000 で `38 + 13/24` tick となるため、
   Exact の拒否と Floor の適用を区別でき、Floor と nearest の取り違えも検出する。
3. 保存後に PPQN を未保存で 960 に戻してから reload した。
   reload が保存済み bundle を読み直さない場合、復元後の PPQN 照合が失敗する。
4. `mise run test … -- --show-output` では区切りの `--` が Cargo に伝わらず、
   引数解析で exit 1 となった。補助コマンド `mise exec -- cargo test --locked
   -p synvelis-app --test tim02_ppqn_smf_app -- --show-output` で 2 fixture が通り、
   実ファイルの長さ・SHA-256・report を採取した。
5. 初回 lint が `verify_chain` の `too_many_lines` を検出した。
   初回 input document の証拠条件を別の assertion に分け、警告の抑制は追加していない。

最終検証は [証跡](../../../evidence/sv126/tim02-ppqn-smf-app-cross.md) を参照。
製品 op の修正、形式的証明、実 OS MIDI・GUI・Plugin ABI の実走は行っていない。
