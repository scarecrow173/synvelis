---
id: "TSPEC-sv28-ruviform-pin-4ad7e1e1"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin 4ad7e1e1 検証仕様"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  verifies:
    - "docs/specs/sv28-ruviform-pin-4ad7e1e1.md"
    - "docs/designs/sv28-ruviform-pin-4ad7e1e1.md"
  references:
    - "evidence/sv28/sv28-ruviform-pin-4ad7e1e1-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-4ad7e1e1-fixture-impact.md"
---

| 検証対象 | `mise run` の必須タスク |
| --- | --- |
| lock / UI | `sync-ui-deps`, `check-ruviform-rev`, `check-ui`, `test-ui`, `build-ui` |
| Workspace / RT | `verify-full`, `test-rt`, `check-headless-deps` |
| 実 ABI と runner | `test-tim04-real-abi`, `test-tim04-l1`, `test-tim03-l1`, `test-pc-c4-l1` |
| Native feature | `check-app-native`, `lint-app-native`, `build-app-native` |
| GPUI 模擬実行 | `check-app-gpui`, `lint-app-gpui`, `test-app-gpui` |
| 実入力 feature の静的検査 | `lint-recording-real-input` |

実 ABI lane は、fixture と runner のビルド、実行されたテスト数、ignored 数、artifact の証跡を照合する。artifact 欠落やテスト未実施を Pass に含めない。

GPUI 模擬実行は実 Window の画素・入力検証ではない。録音 feature の lint と upstream xrun 測定は、Synvelis の実 OS endpoint に対する PCM・時刻・回復の検証ではない。
