---
id: "TESTSPEC-tm03Ts127DynMatrix"
type: "test-spec"
status: "approved"
title: "TIM-03 dynamic tempo edit matrix"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/tim-03-dynamic-tempo-matrix.md"]
---

# TIM-03 dynamic tempo edit matrix テスト仕様

## Purpose

dynamic tempo edit が live plan に反映されるとき、新しい musical source が正しく届き、既存 event の配信性・順序・generation gate が壊れないことを headless endpoint で検出する。

## Fixture / Oracle

in-process recorder plugin、`PluginHost`、`PluginNode`、`GraphRuntime`、`ParamDispatch` を使う。録画する値は physical process length、transport position/status、musical BPM/PPQN、parameter event の payload/frame offset、MIDI key/frame offset とする。event position は media frame、project PPQN は 480、初期 tempo は 120 BPM。48 kHz では 1 project tick=50 frames であり、edit position の前・一致・後はこの代表格子で判定する。

## Matrix

| row family | 件数 | 入力 | 判定 |
| --- | ---: | --- | --- |
| `boundary_refresh` | 12 | W=100/128/256 × offset 0/1/100/last。W100/B100 は次 block head | exact process lengths、parameter 3 件と MIDI 1 件が source-sequence 順に 1 回、frame offset 一致、new BPM/PPQN |
| `transport_state_edit_position` | 24 | stopped/paused/playing × linear 前・一致・後 9、seek target 前後 6、loop region 前・内・後 9 | refresh 後の exact source identity、event preservation、wrong delivery 0、再開後の musical BPM/PPQN が新しい map の exact projection |
| `generation_stale` | 1 | generation 1 bound parameter、seek、refresh | bound event 0、unbound parameter 2、MIDI 1、wrong delivery 0 |
| `edit_sequence` | 5 | 連続追加、undo、redo、undo 後分岐 | revision ではなく snapshot identity、event preservation、plan generation 更新 |
| `ppqn_change` | 1 | tick 480 の tempo event を含む `SetProjectPpqn` 480→960 exact | tick 960 へ exact reprojection、plan/endpoint PPQN 960、event preservation |
| `ppqn_mismatch` | 1 | boundary fault injection で project 960/tempo map 480 | typed `PpqnMismatch`、musical source unavailable、固定 960 fallback なし |
| `unsupported_operations` | 2 | tempo remove/update | production `ProjectOp` で表現不能、Unsupported |

合計 46 行を `evidence/sv127/dynamic-tempo-matrix.jsonl` に記録する。行は `case_id`、`row_family`、`input`、`expected`、`observed`、`verdict`、headless/fake-plugin であること、real ABI/GUI-L2/EXT-L3 が NotRun であることを持つ。

## Guarantees

- refresh で `Play` を追加しない。
- parameter/MIDI の位置、payload、source sequence、transport-generation binding、staged MIDI を保持する。
- generation-bound event を位置 epoch が変わった後に配信しない。
- PPQN mismatch を成功扱いにしない。
- Unsupported/NotRun を Pass に読み替えない。

## Non-Goals / Risk

direct `ParamDispatch`/fake plugin evidence であり、real ABI、app production interior command seam、GUI/EXT-L3、3OS CI acceptance ではない。stopped/paused の musical info は upstream contract 上 absence が正しいため、編集直後ではなく再開後の endpoint で判定する。loop wrap の physical process geometry 自体は既存 frame/boundary matrix に委ね、本仕様は loop region と edit position の関係だけを扱う。
