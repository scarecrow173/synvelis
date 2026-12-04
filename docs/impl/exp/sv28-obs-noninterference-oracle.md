---
id: "EXP-SV28ObsNoninterference01"
type: "impl"
status: "approved"
title: "SV28 OBS non-interference oracle experiment record"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
---

# SV28 OBS non-interference oracle experiment record

実験では、scoped ON の rolling file sink に mode witness が書かれ、degraded file sink では file sink が explicit degraded になりながら stderr sink と recording/commit が継続することを確認した。3 状態で project snapshot bytes が一致するには、session/stream/project ID と commit revision を deterministic に揃える必要がある。乱数や wall clock を project state に入れず、固定 seed の ID generator と同一 scripted input を使う。

sentinel privacy 検査は親 test process 内で file sink を読むだけでは stdout/stderr を網羅できない。そこで同じ test binaryを env guard 付きで child process として再実行し、親が stdout/stderr を capture して検査する。child でも global install は使わず scoped dispatch を使うため、既存 `logging` test の global-install 唯一性を壊さない。

最終的な canonical/補助コマンドの実行結果は `evidence/sv28/obs-noninterference-oracle/` に記録する。失敗や未実行は Pass に読み替えない。
