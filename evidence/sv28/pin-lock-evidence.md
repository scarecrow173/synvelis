# sv28 pin/lock evidence

- before pin: `511e1a7944c35797942ba065c092b9263067c48a`
- after pin: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- final validation integration main: `ff871dbe3a7129b922c98ef0d257709881b69cfc`（merge commit `10ad10a517bd490d07ef8d763b5183102e2cea89` で取込。sv127 TIM-03 fault isolation を含み、TIM-04/player 変更とは非競合）
- lockfile ruviform source count: 36 / 36
- scoped generated diff: ruviform git source 36 行の SHA 置換のみ。crates.io drift・新規 dependency drift は入れていない
- vendor REV: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- frontend dist: `crates/synvelis-app/frontend/dist` は gitignore 済み生成物で commit しない

採否の判断材料として、`Cargo.toml` や manifest へ恒久 rev は追加していない。post-push rollback が必要な場合は force push/history rewrite をせず revert PR / rollback PR とする。
