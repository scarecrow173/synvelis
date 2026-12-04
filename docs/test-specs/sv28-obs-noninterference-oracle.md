---
id: "TSPEC-SV28ObsNoninterference01"
type: "test-spec"
status: "approved"
title: "SV28 OBS non-interference oracle test spec"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
  verifies: ["docs/specs/sv28-obs-noninterference-oracle.md"]
---

# SV28 OBS non-interference oracle test spec

## Rules

- 入力は deterministic scripted backend の stereo F32/48 kHz stream とし、physical device や実 OS audio backendを使わない。
- logging OFF を control、scoped ON と degraded file sink を observability active lane とする。
- 3 状態で同一 session scenario を実行し、media bytes、journal bytes、project snapshot bytes、commit report、reload result を比較する。
- RT measurement window は callback pump のみとし、non-RT writer drain、filesystem、save/commit を含めない。
- sentinel secret/path/PCM は observability sink に現れてはならない。
- degraded sink は build 時点で explicit degraded record になり、recording/commit は継続しなければならない。

## Examples

| Case | 判定 |
| --- | --- |
| `pcm-media-bytes-equal` | scoped/degraded media bytes が OFF baseline と完全一致 |
| `journal-bytes-equal` | scoped/degraded journal bytes が OFF baseline と完全一致 |
| `project-snapshot-bytes-equal` | scoped/degraded の保存 snapshot bytes が OFF baseline と完全一致 |
| `commit-result-equal` | outcome、source/take/clip count、recoverable count が一致 |
| `reload-result-equal` | reload project equality と revision equality が一致 |
| `rt-callback-allocation-drop-nonincrease` | scoped/degraded の allocation/deallocation が OFF baselineを超えない |
| `sentinel-privacy-sink-capture` | stdout/stderr/file sink に sentinel がない |
| `degraded-file-sink-continues` | degraded count 1 で commit `Applied` |

## Guarantees

Pass は deterministic backend headless lane の OS-L1 証拠である。GUI-L2/EXT-L3、physical device、real plugin、macOS/Linux runtime、exact tuple、consumer-verify workflow 置換の証拠ではない。machine-readable summary は additive であり、pass/fail の本体は Rust assertion とする。
