# CTL-02 send-level role oracle verification evidence

## Scope

- Task: synvelis#122 CTL-02 send-level role oracle slice（部分対応。Issue は close しない）
- Branch: `fix/122-send-level-role-oracle`
- Base SHA: `78ff3bab317b2773994bc58edf3753dc462da2fa`
- Target SHA: `b603e5fd81dfbe09eaebbd8cd59afd73565e9eb8`（implementation commit。後続 commit は evidence のみ）
- OS: Windows 11 10.0.26300 (`AMD64`)
- Canonical verification entrypoint: mise tasks。直接 cargo の結果は補助証拠（canonical = mise）としてだけ使う。
- 対象は current-schema persisted snapshot の `synvelis-project` load oracle。GUI-L2、実 plugin ABI、外部 gate、3OS 横断、`*-full`、Feature Matrix、MSRV lane はこの slice のローカル必須検証範囲外。
- schema version bump、migration、crafted snapshot の repair/silent rewrite、通常 write path（`AddSend` / `SetSendGainTarget` / `RoutingEditIntent`）の変更は行わない。

## Implementation and fixture observations

`mise run test synvelis-project --test ctl_02`（exit 0）で次を観測した。

1. positive control
   - `adopt_fixture` の unconfigured send に対し、canonical spec の free target を `add_free_target` で作り、`ProjectOp::SetSendGainTarget` で bind した。
   - apply 後の target は `ControlOwner::Send(send)` / `ParameterRole::SendLevel` に seal され、save 前の `validate_references` が成功した。
   - 同じ project を current `SCHEMA_VERSION`（16）envelope として保存して load すると、load 後の `validate_references` も成功し、`send_level_target_id` が同じ target id を返した。
2. role-only invalid current snapshot
   - positive control と同じ project を clone し、bind 済み target の `role` だけを `ParameterRole::Generic` に書き換えた。
   - `owner` は `ControlOwner::Send(send)` のまま、`kind`/`mapping`/`time_scope`/`capability` は canonical spec のままにした。したがって、この rejection は canonical-spec oracle の field deviation ではなく send gain reference の role invariant を検出する。
   - この crafted snapshot を current `SCHEMA_VERSION` envelope として保存すると、`ProjectController::load` は typed `Error::Validation` で拒否した。
   - validation message には send id、target id、actual role `Generic`、期待 role `SendLevel` が含まれる。
   - load は repair、normalization、silent role rewrite を行わず、ambiguous foreign state を reject する。
3. production oracle
   - `Project::validate_references` の既存 send gain target 検査は、target 存在と send ownership に加えて、参照先 target の role が `ParameterRole::SendLevel` であることを検査する。
   - owner 検査と canonical spec 検査の責務は増やしていない。owner×role compatibility matrix 全般の一般化も行っていない。

## Command results

検証は implementation commit と同一 content のローカル worktree で実行し、その後コード差分はない。

| Command | Result | Exit | Evidence |
| --- | --- | ---: | --- |
| `mise run fmt-check` | 環境失敗（Pass ではない） | 1 | `cargo fmt --all -- --check` が `ファイル名または拡張子が長すぎます。 (os error 206)` を出し、rustfmt usage を表示して終了。Windows の workspace-wide all-package 起動が path/argv 長に阻害された環境起因失敗であり、変更コードの format violation とは切り分ける。 |
| `mise exec -- cargo fmt --package synvelis-project -- --check` | Pass（補助証拠；canonical = mise） | 0 | 変更対象 package の rustfmt check。canonical `fmt-check` の成功と置き換えない。 |
| `mise run check synvelis-project` | Pass | 0 | `cargo check --locked --all-targets -p synvelis-project` 完了。 |
| `mise run lint synvelis-project` | Pass | 0 | `cargo clippy --locked --all-targets -p synvelis-project -- -D warnings` 完了。 |
| `mise run test synvelis-project --test ctl_02` | Pass | 0 | 25 passed / 0 failed。新規 `current_schema_rejects_send_gain_target_with_non_send_level_role` を含む。 |
| `mise run test synvelis-project` | Pass | 0 | 58 test suites / 661 passed / 0 failed（doc-tests 2 pass を含む）。 |
| `mise run check synvelis-player` | Pass | 0 | direct downstream smoke。`cargo check --locked --all-targets -p synvelis-player` 完了。 |
| `mise run test synvelis-player --test ctl_02` | Pass | 0 | direct downstream smoke。3 passed / 0 failed。 |

## Acceptance criteria mapping

### この slice の受入条件

| Slice AC | Result | Evidence |
| --- | --- | --- |
| 1. `SendConfig.gain_target` 参照先 target について、Send ownership に加えて非 `SendLevel` role を typed `Error::Validation` で拒否し、send id・target id・actual role・expected role の evidence を含める | Pass | `crates/synvelis-project/src/project.rs` の role invariant。test で message に send id / target id / `Generic` / `SendLevel` が含まれることを確認。 |
| 2. role だけを `Generic` に書き換え、kind/mapping/time_scope/capability を canonical のままにした current-schema snapshot の load rejection regression test を追加する | Pass | `current_schema_rejects_send_gain_target_with_non_send_level_role`。 |
| 3. mutation 前 fixture の positive control が load/validate に成功し、`send_level_target_id` が同じ target id を返す | Pass | 同一 test 内の positive control。 |
| 4. schema version bump・migration・silent role rewrite を行わない | Pass | implementation commit の production diff は `Project::validate_references` の oracle 追加のみ。`store.rs` / `migration.rs` / write path は unchanged。 |
| 5. 本 evidence と decision log を更新する | Pass | `evidence/sv122/send-level-role-oracle-verification.md`、`evidence/sv122/decision-log.tsv`。 |
| 6. PR 本文を `Refs #122` とし、Issue を close しない | NotRun（evidence 記録時点） | PR 作成時の本文で確認する。 |

### Issue #122 の受入条件との関係

| Issue AC | Result | 判断 |
| --- | --- | --- |
| Fader/Send/Pan/Mute/Solo の GUI/Automation/Save/Undo で 1 Stable Parameter 正本、Send 作成失敗時に Target が孤立せず正当な 1 Undo | 部分対応 | この slice は persisted send gain reference の role invariant を fail-closed にする範囲だけを追加した。GUI、automation endpoint、undo atomicity の広い受入は既存/後続 evidence に残る。 |
| 新旧 Graph/Plugin 能力/FrameBase/Clock 間で古い Raw ParamID が再使用されても誤対象配送ゼロ、Pending/Blocked/Observed 表示分離 | NotRun / 範囲外 | player `ctl_02` は direct downstream smoke として Pass したが、plugin binding generation 全体や表示分離の再検証はこの slice の受入範囲外。 |
| Channel mismatch は承認待ち、未承認で DSP 変換なし。Host/Plugin/Realtime/Offline/2Window と AudioLens 非回帰 | NotRun / 範囲外 | approval flow、realtime/offline/2Window、AudioLens、GUI-L2/EXT-L3/実 plugin ABI はこの persistence-oracle-only slice に含めない。 |

## Notes

- ローカル検証は変更範囲の検証であり、統合検証は merge 後 main SHA に対する必須 CI 結果で確認する。ローカル green を統合 Pass とみなさない。
- docs index（`docs/**/README.md`）は編集していない。Coordinator が統合時に整備する。
- `mise.toml`、`.github/workflows/ci.yml`、`evidence/sv706/`、player/project schema migration 関連ファイル、`Cargo.lock` は変更していない。
