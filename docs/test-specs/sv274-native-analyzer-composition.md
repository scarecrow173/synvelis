---
id: "TSPEC-Sv274NativeAnalyzerComposition01"
type: "test-spec"
status: "approved"
title: "sv274-native-analyzer-composition — test spec"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-native-analyzer-composition.md"
  depends-on:
    - "docs/specs/sv274-native-analyzer-composition.md"
    - "docs/designs/sv274-native-analyzer-composition.md"
  verifies:
    - "docs/specs/sv274-native-analyzer-composition.md"
---

# sv274-native-analyzer-composition — test spec

## Feature: production analyzer composition

### Rule: production helper をそのまま検証する

- **Example**: test は `synvelis_app::composition::compose_script_editor_authority`
  を呼ぶ。test 内で registry/analyzer/model wiring を再実装しない。

### Rule: real native analyzer provenance を pin する

- **Example**: Luau document を completion cursor 付きで analyze すると status は
  `Ready { analyzer_id: "luau-analysis", impl_version }` で、impl version は
  `synvelis-adapter/` で始まる。`fixture` でも `synvelis-luau-port` でもない。

### Rule: live public API definitions が completion に出る

- **Example**: `local f = synvelis` を cursor end で analyze すると、
  `synvelis*` completion labels の集合は document API rows の invocable public
  entries から生成される `synvelis<PascalName>` 集合と一致する。Hidden/non-invocable
  名前は generated completion に出ない。全 completion row は current revision を
  echo する。

### Rule: native type diagnostic と revision echo を pin する

- **Example**: `local x: number = "text"` を analyze すると `kind == "type"` の
  diagnostic が少なくとも 1 件返り、その `source_revision` は document revision
  と一致する。

### Rule: 未登録言語は runtime 起動と別の typed unavailable

- **Example**: 同じ authority を使う Rhai document の analyze は
  `Err(AnalyzerError::Unavailable)`、document status は `Unavailable`。
  authority 自体の composition が成功していることと分けて判定する。

### Rule: truth assembly owner は automation production API

- **Example**: `synvelis-automation` の public discovery test は
  `compose_discovery_gateway` / `capture_run_artifacts` が live fixed gateway
  registry から canonical surface/model/bindings を生成し、bindings が public
  invocable entries と一致することを確認する。
- **Example**: `capture_discovery_script_model` は同じ deterministic model digest を
  返し、少なくとも 1 件の public invocable API を含む。test は gateway wiring や
  capture pipeline を再実装しない。

### Rule: app dependency boundary を pin する

- **Example**: `crates/synvelis-app/Cargo.toml` に `synvelis-cli` production
  dependency はなく、app source に `synvelis_cli::` も `synvelis_gateway` direct
  use もない。CLI boot は automation API を consume し、session lifecycle だけを
  CLI に保持する。

## 非目的

- fake authority wiring、GpuiSimulated semantic、real OS/pixel/IME を本 test の
  evidence に混ぜない。それぞれ既存 lane / 残件 gate に残す。
