# SV-GPUI-02 same-instance editor host 仕様

## production injection

`compose_routing_engine*` は `PluginHostProcessors` を engine に移す前に shared host cell を capture し、engine attach と同じ composition で `SameInstancePluginEditorHost` を app に注入する。呼び出し側は `PluginHost` を直接命名しない。

## op 面の振る舞い

`syn.plugin_dock.open` / `restore` は project-aware resolution を使う。

- host 未注入: 従来どおり `unavailable`。
- stable id が project に無い: `invalid_params`（`UnknownInstance`）。
- stable id は authored だが live endpoint が無い、stale である、generation-retired である: `unavailable`。
- same host instance / same generation endpoint だけが editor session open に到達する。

empty registry では authored stable identity が存在しても endpoint を持たないため `unavailable` であり、fake success にならない。

## evidence の解釈

queued GUI request drain は composite host endpoint が不足するため `Unsupported` とし、空の成功を報告しない。

本 slice の成功 evidence は headless deterministic test、GPUI-simulated/semantic wiring、static native build-link の範囲である。real child HWND、pixel、input、IME、focus の real GUI evidence と混同しない。rf#630 real ABI test plugin を使ったとしても、in-process/headless の defined refusal または capability evidence に留め、Native Dock Pass に昇格しない。
