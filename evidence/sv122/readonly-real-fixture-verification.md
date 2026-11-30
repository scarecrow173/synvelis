# sv122 readonly real fixture verification

## 固定条件

- Date: 2026-12-01
- OS: Windows (Orca worktree)
- synvelis base/head: `e4296c688270daf0e0189c671bd1c1931618cbf6` plus this slice diff
- ruviform resolved revision: `f4d1334ef22af7b9781b27166c763512e8b1f44c`（`Cargo.lock` 単一 pin）
- fixture: VST3/CLAP `test_gain`
- static catalog authority: production composition explicit catalog。host enumeration は偽造していない。

## Fixture surface / catalog

| id | name | flags | range | default | catalog |
| --- | --- | --- | --- | --- | --- |
| 0 | `Gain` | `AUTOMATABLE` | [0,2] | 1.0 | present |
| 1 | `ReadOnlyMeter` | `READONLY` | [0,1] | 1.0 | present |
| 2 | missing probe | `AUTOMATABLE` target capability | [0,2] | 1.0 | absent |

`target_missing` は id 1 ではなく id 2 を使う。test は catalog ids `[0,1]` に id 2 が存在しないことを assert する。

## Machine-readable evidence

`evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl` は canonical `mise run test-pc-c4-l1` の stdout に含まれる `pc-c4-l1-typed-rejects` JSON を format ごとに 1 行で抽出したものである。

### CLAP

- fixture SHA256: `00a1cc63170deb75ebf3d2fde1aa127e53691e4808d98efb9a3ec4a9b69b9db0`（size 1114112）
- runner SHA256: `34cd3ed7d892f5a72fa75623a447d170f623a7896b7539d9454ab231b2fa3d67`（size 1467392）
- descriptor: `org.ruviform-test.clap-test-gain`
- typed reject summary: 16/16 Pass, Unsupported 0
- readonly case: Pass、cause token `param_readonly`、means `bind`、plan staging `false`、session binding record `false`、wrong-target delivery count 0
- missing case: Pass、missing id 2、catalog ids [0,1]、missing id in catalog `false`
- generation/instance pin: graph generation 1→3、instance A generation1 1、instance B 2、instance A generation2 4、capability generation1 `9732733717379686133`

### VST3

- fixture SHA256: `b4f2930962ad65a2f7c3386242fc48e9b85a253ed8c4908fa58e753fecc80ffc`（size 693760）
- runner SHA256: `381fca4cfab789663f8a27046015cab2b340c4e7f570ae8db7cfbd044ac986d9`（size 1450496）
- descriptor: `218a4f6d7c3b059ef1a24c68b9d37e51`
- typed reject summary: 16/16 Pass, Unsupported 0
- readonly case: Pass、cause token `param_readonly`、means `bind`、plan staging `false`、session binding record `false`、wrong-target delivery count 0
- missing case: Pass、missing id 2、catalog ids [0,1]、missing id in catalog `false`
- generation/instance pin: graph generation 1→3、instance A generation1 1、instance B 2、instance A generation2 4、capability generation1 `5451875802195625026`

## Delivery isolation / positive control

VST3/CLAP とも以下が一致した。

- `wrong_target_delivery_count`: 0
- reject value observation A/B: 0/0
- cross-target value observation A/B: 0/0
- PCM reject gain samples: 0
- queue write plan generation unchanged: true
- correct target A: normalized 0.25 / plain gain 0.5、correct target B: normalized 0.375 / plain gain 0.75
- PCM oracle: first unity sample 512、first half sample 576、unity samples 64、half samples 3520

writable positive control が correct target へ delivery されるため、readonly reject の Pass は delivery 全般の失敗を誤検知したものではない。

## Verification results

| command | OS | exit code | verdict | note |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | Windows | 1 | InfrastructureFailure | `cargo fmt --all -- --check` が Windows path length 由来の `os error 206` で起動失敗。Pass とは記録しない。 |
| `mise exec -- cargo fmt -p synvelis-app -- --check` | Windows | 0 | Pass（補助証拠） | 変更クレート scoped rustfmt check。canonical aggregate の代替ではない。 |
| `mise run check synvelis-app` | Windows | 0 | Pass | canonical |
| `mise run lint synvelis-app` | Windows | 0 | Pass | canonical。初回はこの slice の clippy 指摘で fail、修正後に pass。 |
| `mise run test synvelis-app` | Windows | 0 | Pass | canonical。artifact-dependent ignored tests は対象外のまま。 |
| `mise run test-pc-c4-l1` | Windows | 0 | Pass | canonical。real ABI binding 2/2、typed rejects 2/2、RT contract 2/2。 |
| `mise run check synvelis-player` | Windows | 0 | Pass | canonical |
| `mise run test synvelis-player --test pc_c4_binding` | Windows | 0 | Pass | canonical。8/8 pass。fake oracle parity は real fixture Pass の根拠に転用していない。 |

## Boundary / non-goals

- dynamic post-attach parameter removal/re-enumeration: Unsupported。pinned host は real parameter re-enumeration API を公開しない。static absent-param `ParamRemoved` vocabulary を dynamic removal の Pass に読み替えない。
- rf#1090 consumer implementation、output Reported fixture、offline parity、GUI、2Window、Realtime/Offline、AudioLens、cross-oracle、3OS/CI: NotRun。この slice の対象外。
- docs index: NotRun。Worker は `docs/**/README.md` を編集せず、Coordinator が統合時に整備する。
- ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果で確認する。
