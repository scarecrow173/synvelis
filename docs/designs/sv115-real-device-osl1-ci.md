---
id: "DESIGN-SV115OSL1CIM7RQ2Z"
type: "design"
status: "approved"
title: "sv#115 real-device OS-L1 compile/headless CI wiring design"
created: "2026-12-06"
updated: "2026-12-06"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/115"
  changes:
    added:
      - type: "file"
        path: "docs/designs/sv115-real-device-osl1-ci.md"
    modified:
      - type: "file"
        path: ".github/workflows/ci.yml"
      - type: "file"
        path: "mise.toml"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/specs/sv115-real-device-osl1-ci.md"
  implemented-by: []
  depends-on:
    - "docs/designs/ci-os-l1-native-gpui.md"
    - "docs/designs/sv115-post-rf1191-provisioned-rerun.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/sv115-real-device-osl1-ci.md"
    - "evidence/sv115/real-device-osl1-ci/verification.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv115-real-device-osl1-ci.md"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/sv115-real-device-osl1-ci.md"
  references:
    - ".github/workflows/ci.yml"
    - "mise.toml"
    - "crates/synvelis-recording/tests/real_input.rs"
  defers: []
  deferred-by: []
---

# sv#115 real-device OS-L1 compile/headless CI wiring — 設計

## 設計方針

OS-L1 の責務は、対象 OS で `real-device` feature を compile し、hardware を必要としない test だけを確実に実行することにある。physical device の有無や物理特性はこの責務に含めない。したがって lane は compile、test selection の証明、headless test の実行という 3 段に分け、1 つの canonical mise task へ束ねる。

既存 `verify` と `verify-macos` は OS 別 workspace 検証の lane である。新しい job を増やすと checkout、dependency resolution、cache restore を重複させるだけでなく、ci-summary の leg universe も変わる。この slice は step 追加に留め、失敗を既存 leg failure として fail-closed に伝播させる。

## canonical task のデータ形

canonical task は次の 3 つの観測を順に行う。

1. `cargo check -p synvelis-recording --all-targets --locked --features real-device` による compile。
2. `cargo test ... --test real_input -- --list --skip 'real_lane::'` の出力から `: test$` 行を数える非空 guard。
3. `cargo test -p synvelis-recording --locked --features real-device --test real_input` による headless test 実行。

guard で `--skip 'real_lane::'` を使う理由は、`--list` が ignored test も列挙するためである。skip 無しでは hardware lane 10 件を含む 15 件が列挙され、headless test が消えても非空に見える。skip 後の count は `real_lane::` 配下を含まない。現行 source では 5 件が列挙されるが、guard は 5 という数自体を契約にしない。test 追加・削除に追従できるよう、0 より大きいことだけを契約にする。

実行コマンドには `--ignored` も `--include-ignored` も付けない。Rust test harness の既定では ignored test は実行されない。実行出力に ignored test 名が並ぶのは列挙であって実行ではないため、これを hardware lane の実行と混同しない。

## CI wiring

`verify`（ubuntu-latest/windows-latest）と `verify-macos` の `test-gpui` 後、`Assert Cargo.lock unchanged` 前に同じ step を置く。step id は `test-recording-real-device-headless` で固定し、両 job の lane evidence table に `real-device headless` 行を追加する。step に `if` は付けない。未実行や skip は evidence table 上 `not run` となり、leg 成功に偽装されない。

ubuntu leg では cpal の ALSA backend compile のため `libasound2-dev` が必要である。既存の Linux dependency install は GPUI の `libxkbcommon-dev` / `libxkbcommon-x11-dev` を明示する場所なので、この install を壊さず `libasound2-dev` だけを追加する。runner image に既存 package があるかどうかを前提にしない。cpal/ALSA compile がなお失敗する場合は、package を増やす前に missing library、pkg-config、Rust crate feature のどこで失敗したかを切り分ける。

## 境界

この lane は `real-device` feature を有効にした compile を検証するが、`default_host` や物理 device の open を実行しない。headless test は fake device 経由の format negotiation、config 組立、InputAdapter 結線を検証する。`real_lane::` 配下の ignored hardware test、Ruviform virtual endpoint provisioning、GUI Option B、physical Audient iD4、virtual device-loss/fault harness は lane 境界の外である。

PR #884 / run `47554629382` は pin `543dced72218c93df510896a618024fe4eb80748` / Synvelis SHA `54e69eb73f263caf412e4e5b37c08f2482693d78` の Windows virtual endpoint EXT-L3 baseline Pass である。本 slice の OS-L1 lane はその Pass を引き継がず、現在 pin `437aaa8a` での EXT-L3 Pass を主張しない。open-stream typed invalidation と positive overflow injection は正式 Unsupported のままである。

## 却下した案

- 専用 workflow または専用 job の追加。runner setup が重複し、ci-summary の leg universe を変えるため採用しない。
- `cargo test -- --list` だけを guard に使う案。ignored hardware test も列挙されるため、headless selection の非空を証明できない。
- `real_lane::` の test 数を数えて非空とする案。hardware lane の存在を数えるだけで、headless test が選ばれたことにならない。
- `test-recording-real-input` を CI で実行する案。`--ignored` を必要とし、hardware 不在を loud skip する opt-in lane であり、OS-L1 headless laneの要件に合わない。

## 証拠責務

ローカル検証は変更範囲の検証である。branch CI は branch の対象 SHA を検証する。main の最終検証は merge 後の既存 Daily CI が担う。evidence はこの 3 者を分け、ローカル Pass を 3OS CI Pass に転用しない。docs index は Coordinator が統合時に整備する。
