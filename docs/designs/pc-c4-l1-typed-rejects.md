---
id: "DESIGN-pcC4L1TypedReject01"
type: "design"
status: "approved"
title: "PC-C4 L1 typed reject matrix design"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/specs/pc-c4-l1-typed-rejects.md"
  implemented-by:
    - "docs/plans/pc-c4-l1-typed-rejects.md"
  depends-on:
    - "docs/designs/pc-c4-l1-real-abi-binding.md"
    - "docs/designs/tim-03-l1-out-of-process-hosting.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/designs/pc-c4-plugin-binding-design.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# PC-C4 L1 typed reject matrix design

## 境界

この slice が検証する責務は Synvelis の binding/dispatch contract である。Ruviform の
L1 runner、plugin ABI adaptation、lookahead、out-of-process transport は pinned revision
を消費するだけで変更しない。fake fixture `pc_c4_binding.rs` は reject 語彙の比較
oracle であり、real ABI Pass の代替ではない。

## Production control handle の取得

通常の automatic control surface は generation ごとの one-shot `ProcessorControl` を
attach 時に consume する。typed reject matrix は `PluginBindingSession` / `ParamDispatch`
の pin validation を直接観測する必要があるため、テストは初期 project に depth-source
cycle を持たせ、automatic attach が `ControlCycle` で fail-closed になる production
failure mode を使う。これにより one-shot control は public
`take_processor_control` seam から取得できる。

この cycle は control を読むための test-only backdoor ではなく、production project の
compile failure である。cycle を disable しても routing generation は変わらず、
capability generation は target/capability 由来で変わらないため、取得済み control の
graph/capability/instance pin は有効なままである。手動で開くのは automatic surface と同じ
production type（`PluginBindingSession::attach` + `ParamDispatch::new` + `bind`）であり、
fake/in-process/mock dispatch ではない。

この設計は automatic control surface 自体の結合を主張しない。主張するのは、production
composition が生成した real L1 control handle に対する binding/dispatch rejection
contract である。

## Reject matrix の作り方

- foreign instance / same raw param: 2 つの独立した `test_gain` instance を使い、
  instance A の binding record を instance B session へ送る。
- instance pin: public record field を変更した forged record を作る。record は public
  evidence type であり、production API へ改ざん用 backdoor は追加しない。
- frame base: 3 つ目の sacrificial real L1 instance で 44100/1 constructor mismatch を
  起こす。失敗した constructor は plan を stage しない。
- capability/graph generation drift、defunct record、atomic batch: valid record から
  pin を変えた record を staging 前 validation へ通す。
- param removed: 実 fixture の static catalog に存在しない param id 1 を宣言した stale
  target capability を bind する。これは dynamic post-attach removal ではなく、static
  catalog absence による同じ `ParamRemoved` vocabulary の evidence として記録する。
- unsupported means: real `test_gain` capability を production `eval_event` /
  `lower_event` に通し、`Immediate` rejection を観測する。
- queue full: 実 L1 node の bounded control queue を production `TransportCommand`
  request で満たし、後続 parameter write が `DispatchError::QueueFull` で reject され、
  plan generation が変わらないことを観測する。
- rebind: production `SetProcessorBinding` で authored `PluginRef` version を変え、
  新しい persisted/stable instance id と replacement generation を作る。旧 record は新
  instance session で `InstanceMismatch` になる。

## Oracle 分離と honesty

`DispatchStage::Dispatched` は plan×span projection であり endpoint acknowledgement
ではない。frame evidence は per-instance production `ParamDispatch` ledger、value/law
evidence は PCM oracle と分離する。sample-exact PCM timing は主張しない。

positive isolation oracle では、target A を audible PCM target、target B を同じ raw
`ParamId(0)` を持つ独立 control-ledger target にする。A の normalized 0.25 は plain
gain 0.5、B の normalized 0.375 は plain gain 0.75 である。PCM は最初に unity gain、
その後 half gain を観測し、reject value 1.32 相当出力が 0 sample であることを要求する。
両 ledger では reject value、cross-target value の observation が 0 件であることを要求する。

## Unsupported boundary

`test_gain` は read-only parameter を公開しないため、read-only reject は real fixture 上で
Unsupported とする。dynamic post-attach parameter removal は pinned host に real parameter
re-enumeration API がないため Unsupported とし、static catalog absence の `ParamRemoved`
語彙 evidence と混同しない。
