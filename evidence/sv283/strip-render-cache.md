# Evidence summary — CB-06 Strip render cache identity headless slice

Date: 2026-12-03。対象 Issue: `Refs #283`（Issue は close しない）。base SHA / 測定時 HEAD SHA はともに `a21262b6fda78743183bd023af4dfb64b588eed2`（最新 `origin/main` から作成直後の作業 base。最終 PR head は PR 本文に記録する）。ruviform resolved rev は `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。

前提 PR の merge commit はすべて測定 HEAD の ancestry にあることを確認した: PR #447 `89c519c041edb4e0d8f9507ef185cf8c582c9ec7`、PR #547 `9155f2049597e83169d1f4ed315c966152867e13`、PR #549 `4e0e8a53a3810211b22c4cc339ce7489b455ba26`、PR #551 `4fa68da70e636dd9e6155255da21f96bd5c704e6`。

## 判定語彙

- **Pass (headless)**: headless integration test または canonical lane が実際に実行され exit 0。
- **Fail**: 実行したが exit 非 0。
- **NotRun**: 本 slice で実行していない。
- **Unsupported**: 本 slice の contract 上対象外。

## 受入条件との関係

| AC | 本 slice の判定 | 証拠 |
| --- | --- | --- |
| CB-STRIP-RCP-01 | Pass (headless cache identity) | `crates/synvelis-render/tests/cb06_strip_render.rs` 7 件。Bus/Send/Sidechain dependency は closure/recipe/artifact identity に反映され、非対象 strip/live project は不変。unsafe cutset を Exact/Preview にしない。RT render・実 PCM・Exact audition への昇格はしない。 |
| CB-STRIP-01 | Pass (既存 headless、再検証) | 既存 `cb06_strip_fields.rs` と `mise run test synvelis-project`。本 slice では render fixture でも同一 stable `StripId` モデルを使用。 |
| CB-STRIP-02 | Pass (既存 headless、再検証) | 既存 project suite。本 slice は render key/closure に対する scoped edit 分離を追加検証。 |
| CB-STRIP-03 | Pass (headless boundary inventory) | `cb_strip_rcp03_boundary_inventory_is_typed_and_cross_scope_rewire_is_rejected`。外部 sidechain feed/foreign strip target の無断再接続・編集を拒否。 |
| CB-STRIP-04 | Pass (既存 headless、範囲外変更なし) | Adopt 1 CAS/Undo は既存 main 実装と既存 test を前提。本 slice では変更せず。 |
| CB-STRIP-05 | NotRun (RT/PCM oracle) | SF-06 RT/PCM oracle、実 render、実 plugin、GUI、3OS は本 slice に含めない。headless Pass を昇格しない。 |

## 個別 test verdict

| case | driver | verdict | detail |
| --- | --- | --- | --- |
| `cb_strip_rcp01_branch_pin_revalidates_payload_schema_and_reference` | `cargo test -p synvelis-render --test cb06_strip_render`（補助証拠; canonical は mise） | Pass | payload digest/schema/reference revalidation、effective project への scoped edit 反映、corrupt/schema/unknown branch fail-closed。 |
| `cb_strip_rcp02_scoped_edit_moves_candidate_recipe_not_live_or_foreign_strip` | 同上 | Pass | scoped fader edit で candidate key/closure digest が変わり、adopted/live/foreign key-strip は不変。 |
| `cb_strip_rcp03_boundary_inventory_is_typed_and_cross_scope_rewire_is_rejected` | 同上 | Pass | mask 相応の Send/Main/Sidechain inventory、cross-scope rewire の typed reject。 |
| `cb_strip_rcp04_verified_artifact_reuse_and_stale_are_recipe_typed` | 同上 | Pass | verified artifact が same semantics/no-op revision-only で Exact eligible、意味差で旧 key Stale/新 key Missing。 |
| `cb_strip_rcp05_send_sidechain_closure_drives_temporal_invalidation_fail_closed` | 同上 | Pass | SendConfig/key strip/sidechain edge が closure に入り、closure 外 object は invalidation なし。 |
| `cb_strip_rcp06_shared_sidechain_upstream_moves_both_branch_keys_together` | 同上 | Pass | shared sidechain upstream edit が candidate/adopted 双方の key を同じ値へ伝播。 |
| `cb_strip_rcp07_bus_strip_scope_uses_same_render_identity_contract` | 同上 | Pass | bus-owned strip scope でも candidate bus fader edit だけが candidate recipe key を動かし、live/adopted は不変。 |

## 実装修正の判断

7 件の invariant は現行 main 実装で満たされていた。したがって production source、既存 RCP-01/RCP-07 test、`cb06_strip_fields.rs` は変更していない。この判断は fixture を本物の project/variant/render/artifact API に通して確認した結果であり、mock の同一 object 返却による見かけ上の reuse ではない。

## Non-claims / 残件

- RT render orchestration、実 PCM、実 plugin、VST3/CLAP/市販 plugin、GUI、AudioLens、3OS final acceptance、製品最終受入は NotRun/Unsupported。
- `RecipeKey` 一致は bit-identical PCM の証明ではない。artifact lookup/cache reuse は manifest/eligibility/provenance の型付き判定としてのみ主張する。
- RCP-05/#294 の broad BranchRenderView は再実装していない。
- docs index（`docs/**/README.md`）は編集していない。Coordinator が統合時に整備する。
