# SV-GPUI-02 same-instance editor host テスト仕様

## deterministic headless tests

`crates/synvelis-app/tests/plugin_dock.rs` に production composition を通る試験を追加する。

1. `production_injected_host_opens_same_live_instance`
   - test factory/plugin を composition registry に登録する。
   - project が発行した stable id を `syn.plugin_dock.open` に渡す。
   - plugin 本体の `open_gui` が redeemed parent lease を受けたことを観測し、same host instance への到達を証明する。
2. `production_injected_host_empty_registry_is_unavailable`
   - authored stable identity はあるが registry/endpoint が無い構成で open する。
   - `invalid_params` ではなく `unavailable` が返ることを固定する。

3. `composition::tests::same_instance_resolution_*`
   - matching live endpoint だけが `Live(handle)` になること、unknown stable id、missing/foreign endpoint、generation-retired handle、`capability_revision` drift がそれぞれ `UnknownInstance` または `Unavailable` に fail-closed することを unit level で固定する。

既存 fake host/panel tests は lease redemption、二重 open、close/save/restore、window loss、foreign authority refusal を引き続き固定する。

## 検証分類

- Pass: 上記 headless deterministic tests、app crate の static check/lint/test。
- NotRun: real GUI、real child HWND、pixel/input/IME、PD-01〜07。
- Unsupported: 現行 ruviform pin での L1 docked/reattach（wire contract 上 floating-only）。
- Deferred: 市販 plugin、AU 実GUI、macOS/Linux 実GUI、computer-use 実GUI受入。
