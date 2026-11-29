---
id: "DISC-cX53mFxHkXEKCLagpEtJeK"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin ef848f5c 差分調査"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "evidence/sv28/"
    modified:
      - type: "file"
        path: "Cargo.lock"
      - type: "file"
        path: "crates/synvelis-player/src/plugin_state.rs"
      - type: "file"
        path: "crates/synvelis-player/tests/tim04_plugin_state.rs"
      - type: "file"
        path: "crates/synvelis-player/tests/tim04_real_abi_state.rs"
      - type: "file"
        path: "crates/synvelis-player/tests/tim04_l1_abi_state.rs"
    deleted: []
    renamed: []
    moved: []
    generated:
      - type: "file"
        path: "ui/vendor/ruviform"
      - type: "file"
        path: "crates/synvelis-app/frontend/dist"
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by:
    - "docs/specs/sv28-ruviform-pin-ef848f5c.md"
    - "docs/designs/sv28-ruviform-pin-ef848f5c.md"
    - "docs/test-specs/sv28-ruviform-pin-ef848f5c.md"
  verifies: []
  verified-by: []
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/ruviform-ef848f5c-diff-review.md"
    - "evidence/sv28/tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `511e1a7944c35797942ba065c092b9263067c48a`
- after pin: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`（Cargo.lock の 36 ruviform sources が単一 SHA）
- synvelis dispatch base: `5f8e6a271870344f186e9b0de958c035f6a8b3eb`
- final validation integration main: `ff871dbe3a7129b922c98ef0d257709881b69cfc`（merge commit `10ad10a517bd490d07ef8d763b5183102e2cea89` で取込。sv127 TIM-03 fault isolation を含み、TIM-04/player 変更とは非競合）
- candidate range: 41 commits、`crates/` は 47 files / +10,284 / -715
- dispatch時 main は `697f7377de1abdaa9e2586134d52625aaf9b70e5` だが diff は docs/evidence-only のため candidate `ef848f5c` で freeze継続。対象は rf#1009 の `docs/designs/README.md`、`docs/designs/issue-1009-output-render-underrun.md`、`docs/designs/issue-1009-virtual-xrun-injection.md`、`evidence/rf1009/output-render-underrun-investigation.md` のみ。

## 調査結果

rf#1070 は `HostError::PermissionDenied`、wire v10、VST3/CLAP `test_fault` の state surface/permission trigger `(8.0, 9.0]` を追加する consumer-visible change。rf#1071 は offline render attestation foundation、rf#1072 は state capture agreement foundation と wire v11 を追加するが、どちらも foundation/seam であり本 slice の既存 byte-only state adapter への強制移行ではない。

公開 API の削除は確認されず、変化は additive enum/型/wire version/fixture behavior が中心。Synvelis 側で意味を失うのは `PluginStateHost::map_host_error` の wildcard に落ちる plugin-originated permission denial であり、TIM-04 の stateless 前提と capability evidence が upstream fixture 契約と不一致になる。

詳細は `evidence/sv28/ruviform-ef848f5c-diff-review.md` に記録する。
