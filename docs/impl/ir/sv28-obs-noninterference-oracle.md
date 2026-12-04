---
id: "IMPL-SV28ObsNoninterference01"
type: "impl"
status: "approved"
title: "SV28 OBS non-interference oracle implementation record"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
---

# SV28 OBS non-interference oracle implementation record

`crates/synvelis-app/tests/obs_noninterference.rs` は production src を変更せず、既存 public API を合成する。`InputSession::open` が返す writer ends を `StreamWriter::create` に接続し、scripted input を session end まで pump して staging media/journal を finalize する。その後 `CloseSession`、`commit_session`、directory bundle save、HEAD reload を実行する。

logging は global install ではなく scoped dispatch を使う。scoped ON では stderr JSONL と rolling file JSONL を有効化し、degraded file sink では rolling file directory の祖先を通常ファイルにして best-effort sink failure を発生させる。health handle は writer guard drop 後に snapshot し、sink kind ごとの `events_written` を witness として使う。

RT 測定では `stats_alloc` global allocator を test binary にだけ設定し、warm-up 後の 1 callback pump を `Region` で測る。測定は deterministic backend の headless contract であり、実 audio device の RT 保証ではない。privacy は secret/project metadata、sentinel path、sentinel PCM の文字列表現を stdout/stderr capture と file sink 内容から検査する。stdout JSONL は `lane=sv-obs-noninterference` で case ごとに 1 行出力する。
