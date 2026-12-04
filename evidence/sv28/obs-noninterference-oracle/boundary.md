# SV28 OBS non-interference oracle evidence boundary

- Lane: deterministic scripted backend 上の headless OS-L1。
- 主張するもの: logging OFF/scoped ON/degraded file sink で recording staging media、journal、commit、project save/reload の観測結果が変わらないこと。測定 window 内の deterministic callback allocation/drop が増えないこと。sentinel secret/path/PCM が scoped stderr/file sink 出力に現れないこと。
- 主張しないもの: GUI-L2、EXT-L3、physical device、real plugin、実 OS audio backend、macOS/Linux runtime、exact current-main tuple、ruviform consumer-verify workflow の static owner not_run 置換、Issue #28 の close。
- ruviform resolved rev: `29ee79587b4c80327e7a6532722a7a519a976c52`（pin は変更しない）。
- machine-readable stdout JSONL は additive evidence であり、ruviform 側 emitter/ingest への接続は後続 slice。
