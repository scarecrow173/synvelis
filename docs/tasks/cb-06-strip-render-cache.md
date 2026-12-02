---
id: "TASK-Cb06StripRenderCache01"
type: "task"
status: "approved"
title: "CB-06 Strip render cache identity — task checklist"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/283"
---

# CB-06 Strip render cache identity — task checklist

- [x] 最新 `origin/main` から branch を作成し、前提 PR の包含と ruviform rev を確認した。
- [x] project/render/artifact の既存契約を診断した。
- [x] `cb06_strip_render.rs` に 7 件の headless integration test を追加した。
- [x] payload/schema/reference pin の fail-closed 再検証を固定した。
- [x] scoped edit・foreign strip・shared sidechain upstream の recipe key/closure 挙動を固定した。
- [x] verified artifact の reuse/stale/missing を typed eligibility として固定した。
- [x] 必要な production 修正がないことを test で確認した。
- [x] 本 slice の docs を追加した。
- [x] canonical verification の最終結果を evidence に反映した。
- [ ] docs index を同期する（Coordinator が統合時に担当）。
