# SV232 legacy WebView 撤去 gate 判定

Date: 2026-12-09. Base: synvelis `1ace6465a5605fac327481e7a149a1a3fc2dcc7b`. Ruviform resolved rev: `437aaa8ab81a23c92915573dcd56c50fbb817899`.

この文書は synvelis#232 の物理撤去 slice に先立つ evidence 査読結果である。`evidence/sv114` と `evidence/sv176` の `NotRun` を `Pass` に変更しない。コード、CI lane、依存、ruviform pin は変更しない。

## 判定

現行 evidence は legacy WebView/SolidJS 経路の物理撤去を正当化しない。webview frontend が実際に提供していた Project、Transport、Fader、Mixer、Viz 表示について、native 経路の Windows GUI-L2 実走 evidence が不足する。したがって bin、feature、frontend、mise lane、CI lane、tool、dependency の撤去は行わない。

## 査読した evidence

- `docs/discovery/sv232-legacy-webview-inventory.md` の機能対応表。Project、Transport、Fader、限定的 Mixer、Viz 表示が webview frontend 側の提供機能であり、Undo、2Window、Plugin Panel は frontend が提供していなかったと分類されている。
- `evidence/sv114/svt-headless-l1.md`。SVT-01〜09 は headless/semantic evidence であり、real OS window、user input、focus、IME、DPI、pixel capture、native dock、plugin editor を証明しないと明記されている。
- `evidence/sv114/sv-os-real-run.jsonl`。SV-OS-01〜05 の real-os lane row は `pass` だが、各 row の detail は real OS input、pixel、IME、native dock evidence を claim しないと明示する。
- `evidence/sv114/acceptance-ledger.md`。AC6 は real input/pixel vertical slice の実装後も interactive 実走 acceptance が `NotRun`/pending と読むと記録されている。
- `evidence/sv114/sv-os-real-input-pixel-verification.md`。SV-OS-01 `project.save` 限定の input/pixel code path は compile/headless Pass だが、interactive real OS input/pixel は `NotRun` である。
- `evidence/sv176/acceptance-ledger.md` と `evidence/sv176/pd-01-07-case-definitions.md`。PD-01〜07 の Real OS/Real Plugin ABI/Native Dock row は `NotRun` である。
- `evidence/sv176/s3-real-dock-preflight.md`。PD-01/PD-02 は Required かつ `NotRun` であり、この文書は実行結果ではない。`evidence/sv176/s6-explicit-plugin-registry.md` は explicit registry と same-instance headless wiring を記録するが、Mixer UX、real OS window、real child HWND、pixel/input/IME/popup、PD-01〜07 を残作業または `NotRun` に留める。

## 2026-12-09 real lane probe

補強として、対話型 Windows console session で `SYNVELIS_SV114_REAL_EVIDENCE=evidence/sv232/sv-os-real-lane-probe.jsonl mise exec -- cargo test -p synvelis-app --locked --features real-os-scenario --test sv_os_real -- --nocapture` を実行した。test process は exit 0 だったが、これは lane が fail-closed に結果を記録できたことの Pass であり、GUI-L2 acceptance の Pass ではない。

`evidence/sv232/sv-os-real-lane-probe.jsonl` の結果は次のとおりである。SV-OS-01 は semantic catalog verdict Pass だが real input/pixel augmentation combined verdict は `NotRun` で、OS automation pointer injection は `component project.save has no painted bounds yet` のため実行されず、capture だけが Pass だった。SV-OS-02〜05 は lane-scoped semantic Command/Receipt/view-state proof で Pass だが、各 row は real OS input、pixel、IME、native dock evidence を claim しない。この probe は撤去判定を変えず、不足 evidence が現行 head でも再現することを確認した。

## 機能ごとの判定

| 機能 | webview 経路の提供 | 現行 native evidence | 撤去判定 |
| --- | --- | --- | --- |
| Project | あり。project panel と project new/open/save | Headless L1 は Pass。SV-OS-01/04 の real-os row は semantic Command/Receipt/view-state proof に限定され、real user input、pixel、production receipt、real window 経由の project truth evidence がない | 不足。撤去不可 |
| Transport | あり。transport bar の play/stop/seek | Headless L1 と GPUI-simulated は Pass。SV-OS-04 の real-os row は semantic proof に限定され、実入力、表示画素、実 Window 経由の transport state evidence がない | 不足。撤去不可 |
| Fader | あり。console view の fader strip | Headless L1 と GPUI-simulated は Pass。SV-OS-03 は real pointer gesture、focus、pixel を実走していない | 不足。撤去不可 |
| Mixer | 限定的な strip と meter 連動 | Headless L1 は meter/viz bounded contract を覆う。SV-OS-06 の theme/density/DPI/pixel、実 canvas/pixel は `NotRun` | 不足。撤去不可 |
| Viz 表示 | あり。waveform/meter 表示面 | `svt-headless-l1.md` SVT-06 は bounded query/resync の semantic evidence で、real canvas/pixel は `NotRun` | 不足。撤去不可 |
| Undo | frontend 未提供 | Headless L1 は Pass。撤去で失われる webview 機能はないが、Issue #232 の Windows L2 条件が Undo を含む限り SV-OS-03 の real input evidence が必要 | parity 欠落なし。最終 acceptance では未解決 |
| 2Window | frontend 未提供 | Headless L1 と GPUI-simulated は Pass。撤去で失われる webview 機能はないが、Issue #232 の Windows L2 条件が 2Window を含む限り SV-OS-05 の real focus/input/pixel evidence が必要 | parity 欠落なし。最終 acceptance では未解決 |
| Plugin Panel / Native Dock | frontend 未提供 | 撤去で失われる webview 機能はない。PD-01/02 は Required・`NotRun` で、製品 load/host wiring、Mixer 操作、実 slot、実 child HWND、pixel/focus/input evidence がない | parity 欠落なし。Native Dock gate は未達 |

最初の 5 機能だけでも撤去条件を満たさない。Undo、2Window、Plugin Panel の分類を狭義の parity 欠落と見なしても、この結論は変わらない。

## 不足 evidence と owner

| 不足 evidence | Owner | 必要な記録 |
| --- | --- | --- |
| Project/Transport/Fader/Mixer/Viz の Windows GUI-L2。実 GPUI Window、実 user input、focus、表示/pixel、製品 Receipt、独立 Project oracle を同一 run で照合する | synvelis#114。共有 runner 契約は ruviform#313/#631 の成果を使う | SV-OS-01、SV-OS-03、SV-OS-04、SV-OS-06 の executed row。`NotRun` のままの項目を Pass にしない |
| 2Window/Focus/IME/shortcut の Windows GUI-L2 | synvelis#114。共通 OS input driver は ruviform#313 | SV-OS-05 の executed row。focus/geometry observation だけを L2 Pass にしない |
| PD-01/02 Native Dock EXT-L3。production Host、Mixer からの操作、実 child HWND、pixel/resize/tab/focus/input、Project/RT oracle | synvelis#176。rf#630/#631 の fixture/runner は upstream 側 infrastructure | PD-01/02 executed row。`s3-real-dock-preflight.md` の必須残作業完了後に実走する |
| 将来の撤去後 SHA に対する Windows/macOS/Linux OS-L1 CI 照合 | synvelis#232 / Coordinator CI 証拠工程 | 対象 SHA の Native Build/Link、Headless/RT/Feature、製品 Oracle の Run URL。job green だけを個別 case Pass にしない |

## 再評価条件

物理撤去を再評価できるのは、webview frontend が提供していた各機能について native 経路の Windows GUI-L2 evidence が記録され、synvelis#232 の残り受入条件との関係が明示されたときである。Native Dock を撤去条件に含める判断を維持する限り、PD-01/02 の Required evidence も必要である。GUI-L2 evidence がなくても撤去できると判断するには、機能ごとに webview 非提供または acceptance 非該当であることを棚卸し台帳と Issue 本文で確認しなければならない。

## この判定で変更しないもの

- `src/bin/synvelis.rs`、`webview` feature、`ruviform-ui-webview` dependency、`ui/` frontend、mise/CI lane、tool、packaging。
- `build.rs`、`tools/check-ruviform-rev.mjs`、`src/revision.rs` の単一 revision guard。
- driver-neutral の Project/Service/Window/IPC 意味論と `syn.*` op surface。
- `docs/` と `evidence/` の歴史記録。
- ruviform pin と `Cargo.lock`。
