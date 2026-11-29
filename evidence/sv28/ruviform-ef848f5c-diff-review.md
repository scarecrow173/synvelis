# sv28 ruviform diff review — 511e1a7944c35797942ba065c092b9263067c48a..ef848f5c

- 実測日: 2026-11-29
- before: `511e1a7944c35797942ba065c092b9263067c48a`
- target: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- commit count: 41
- `crates/` diff: 47 files / +10,284 / -715
- synvelis dispatch base: `5f8e6a271870344f186e9b0de958c035f6a8b3eb`
- final validation integration main: `ff871dbe3a7129b922c98ef0d257709881b69cfc`（merge commit `10ad10a517bd490d07ef8d763b5183102e2cea89` で取込。sv127 TIM-03 fault isolation を含み、TIM-04/player 変更とは非競合）
- dispatch時 main は `697f7377de1abdaa9e2586134d52625aaf9b70e5` だが diff は docs/evidence-only のため candidate `ef848f5c` で freeze継続。`ef848f5c..697f7377` は rf#1009 の `docs/designs/README.md`、`docs/designs/issue-1009-output-render-underrun.md`、`docs/designs/issue-1009-virtual-xrun-injection.md`、`evidence/rf1009/output-render-underrun-investigation.md` のみ。

## 分類

| upstream | 分類 | 本 slice の扱い |
| --- | --- | --- |
| rf#1070 / PR #1073 | `HostError::PermissionDenied`、wire v10、VST3/CLAP state-permission fixture、wire tag 11。consumer-visible additive behavior change | 必須適応。adapter mapping と TIM-04 real ABI/L1 oracle を更新 |
| rf#1071 / PR #1074 | offline render attestation foundation。additive seam | 非採用。通常 attach の `OfflineRenderSupport::Unknown` 維持、`Verified` harness NotRun |
| rf#1072 / PR #1076 | state capture agreement foundation、wire v11、capability bit。additive seam | 非採用。byte-only SaveState/RestoreState adapter を維持し、observed quality を Coordinated へ昇格しない |
| rf#1009 drift | docs/evidence-only | pin target から除外するが freeze 根拠として記録 |

公開 `pub` item の削除は確認されず、主要な影響は additive enum/型/wire version/fixture behavior。TIM-04 では `test_fault` が unarmed state capability を持ち、RFST v2 と RFFD v1 は別 codec として扱う。
