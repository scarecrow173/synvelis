# ruviform `ef848f5c..36867def` diff review

- review date: 2026-11-30
- before: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- after/freeze target: `36867defc8db395768ddf397bfe746466dcb8542`
- freeze method: `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main`
- commit count: 16
- `crates/` diff: 21 files, +7,789 / -113
- whole-tree diff: 179 files, +108,666 / -274（大半は upstream evidence/docs）
- UI TS diff: 0 files
- upstream root `Cargo.toml` diff: なし
- manifest diff: `crates/ruviform-plugin-test-clap/Cargo.toml` と `crates/ruviform-plugin-test-vst3/Cargo.toml` の dev-dependency 追加のみ（external package 追加なし）
- `crates/` diff の削除行 scan: 公開 `pub` item の削除行 0 件（`pub(crate)` を含む公開 API 削除は確認されず）
- `ruviform-plugin-core` diff: 0 files
- VST3/CLAP `fault` fixture source diff: 0 files

## commit series（再測定）

```text
697f7377 docs(rf1009): output render underrun の観測契約を確定 (#1077)
49726100 docs(rf1009): output render underrun の matrix 判定を同期
f2b84657 docs(rf1009): runtime/formal verification の NotRun を記録
f1865381 Merge pull request #1078 from scarecrow173/docs/1009-output-render-underrun-matrix
5e4b4dba feat(plugin-export): pass through coordinated state capture
919cc389 Merge remote-tracking branch 'origin/main' into feat/1072-production-runner-capture
fab6f310 docs(rf1072): record production runner capture verification
8671f77f docs(rf1072): normalize verification evidence formatting
6367c6f7 Merge pull request #1080 from scarecrow173/feat/1072-production-runner-capture
ee29d0aa feat(plugin): real ABI offline render verification harness (#1079)
2d5a99f3 feat(ci): OBS-06 consumer oracle lane wiring for AudioLens/Synvelis (#1081)
6dff97d7 test(plugin): rf#1071 AC8 offline crash/timeout outcome matrix (#1082)
2cd67b18 feat(plugin): real ABI coordinated state capture for VST3/CLAP test_stateful (Refs #1072) (#1083)
41a63bc7 test(281): add exact tuple oracle evidence (#1085)
aee734f3 feat(plugin): integrate capture provenance into offline attestation (#1086)
36867def test(audio): input xrun PortCls/WMI traceによる原因切り分け (#1084)
```

## changed crate files

```text
M  crates/ruviform-audio-plugin-bridge/src/attach.rs
M  crates/ruviform-audio-plugin-bridge/src/cap.rs
M  crates/ruviform-audio-plugin-bridge/src/lib.rs
M  crates/ruviform-audio-plugin-bridge/tests/e2e.rs
M  crates/ruviform-audio-plugin-bridge/tests/offline_attestation.rs
M  crates/ruviform-plugin-clap/src/host.rs
M  crates/ruviform-plugin-export/src/bin/ruviform-plugin-l1-runner.rs
M  crates/ruviform-plugin-export/src/lib.rs
M  crates/ruviform-plugin-export/tests/l1_runner_e2e.rs
M  crates/ruviform-plugin-export/tests/l1_video_runner_e2e.rs
M  crates/ruviform-plugin-host/tests/l1_proxy_e2e.rs
M  crates/ruviform-plugin-test-clap/Cargo.toml
M  crates/ruviform-plugin-test-clap/src/stateful.rs
A  crates/ruviform-plugin-test-clap/tests/l1_offline_render_test_plugin_e2e.rs
M  crates/ruviform-plugin-test-clap/tests/l1_stateful_test_plugin_e2e.rs
M  crates/ruviform-plugin-test-vst3/Cargo.toml
M  crates/ruviform-plugin-test-vst3/src/factory.rs
M  crates/ruviform-plugin-test-vst3/src/stateful.rs
A  crates/ruviform-plugin-test-vst3/tests/l1_offline_render_test_plugin_e2e.rs
M  crates/ruviform-plugin-test-vst3/tests/l1_stateful_test_plugin_e2e.rs
M  crates/ruviform-plugin-vst3/src/host.rs
```

## upstream 分類

| 領域 | 実測分類 | Synvelis の扱い |
| --- | --- | --- |
| rf#1070 plugin-originated state permission denial | **range 外**。`HostError::PermissionDenied`、wire host-error tag 11、`test_fault` permission trigger は before pin `ef848f5c` に既に存在する。target range では plugin-core/fault fixture 不変 | Synvelis 側の既存 adapter mapping と TIM-04 oracle を target SHA で再検証する。重複実装しない |
| rf#1071 offline render attestation | target range で real ABI offline verification harness、AC8 crash/timeout outcome matrix、capture provenance integration が追加される。通常 `attach` は attestation なしで `OfflineRenderSupport::Unknown` のまま | 採用しない。`attach_with_offline_attestation` は呼ばず、Synvelis の real ABI `Verified` harness 未実測を記録する |
| rf#1072 coordinated state capture | target range で production runner positive pass-through、wire v11 agreement verbs の runner 実装、VST3/CLAP `test_stateful` fixture-private opt-in seam、capture provenance が追加される。byte-only `SaveState`/`RestoreState` は残る | 採用しない。`BeginStateCapture`/`CaptureState`、token/capability を consumer adapter へ接続しない。`CaptureMode::Coordinated` request を observed quality へ昇格しない |
| rf#281 OBS-06 consumer oracle wiring | CI/evidence infrastructure。exact tuple oracle evidence が upstream に追加される | Synvelis repo 変更不要。consumer-verify/OBS tuple は partial progress であり、exact candidate evidence がない限り製品 Pass に転用しない |
| rf#1009 audio observability | input xrun PortCls/WMI traceと output underrun observability docs/evidence | Synvelis#115 endpoint acceptance を前進させる証拠として使わない |
| consumer-verify manifest normalization | 本 range には `.github/workflows/consumer-verify.yml` と contract test 差分があるが、Synvelis 側 manifest 変更は不要 | scratch consumer-verify success を Synvelis pin の Pass に読み替えない |

## consumer impact 評価

- `ruviform-plugin-export` runner は `BeginStateCapture`/`CaptureState` を dispatch できるようになったが、既存 `SaveState`/`RestoreState` verb の wire contract を削除しない。Synvelis TIM-04 L1 runnerは byte-only verb を継続利用できる。
- CLAP/VST3 host adapter には fixture-private state-capture seam の検出が追加された。標準 VST3/CLAP plugin 全般の capability 宣言ではなく、Synvelis はこの seam を利用しない。
- `ruviform-audio-plugin-bridge` には offline capture provenance 型と検証が追加された。positive `Verified` には scope/evidence/capture provenance の一致が必要で、通常 `attach` の projection は `Unknown` のままである。
- upstream capability matrix では L1 coordinated/offline の scoped fixture evidenceが `Verified` に更新された。これは upstream matrix の記録であり、Synvelis 側 acceptance や `StateCaptureQuality::Coordinated` の観測品質ではない。
- public API 削除・UI TS 差分・external dependency drift は確認されなかった。compile/runtime の非回帰は canonical lane で検証する。
