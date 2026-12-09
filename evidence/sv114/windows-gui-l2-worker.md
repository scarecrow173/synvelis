# synvelis#114 Windows GUI-L2 worker evidence

## Run

- Lane: `SYNVELIS_SV114_REAL_EVIDENCE=evidence/sv114/sv-os-real-gui-l2-worker.jsonl mise exec -- cargo test -p synvelis-app --locked --features real-os-scenario --test sv_os_real -- --nocapture`
- Host: Windows interactive desktop, real GPUI windows, win32 SendInput preflight available.
- Machine-readable rows: `evidence/sv114/sv-os-real-gui-l2-worker.jsonl`.

## Result

This run is negative/control evidence, not a GUI-L2 pass. The lane opened the real main/secondary windows and captured nonzero pixels for the SV-OS-01 probe, but every SV-OS row remains `NotRun` for removal-gate purposes.

| case | verdict | reason |
| --- | --- | --- |
| SV-OS-01 | NotRun | `project.save` cannot be aimed by the real OS pointer runner because the pinned ruviform GPUI renderer does not record painted bounds for `Button` components. Capture itself was `captured` with nonzero pixels. |
| SV-OS-02 | NotRun | Only lane-scoped semantic Command/Receipt/view-state evidence exists; same-run real input/pixel/production-service receipt evidence was not executed. |
| SV-OS-03 | NotRun | Same blocker class: semantic evidence exists, but no production-wired same-run real input/pixel row exists; table/button targets also lack painted bounds upstream. |
| SV-OS-04 | NotRun | Same blocker class; `transport.play` is a Button and has no upstream painted bounds for `os_pointer_move_to`. |
| SV-OS-05 | NotRun | Real focus/geometry was observed, but IME/shortcut/input/pixel/production-receipt evidence was not executed. |
| SV-OS-06 | NotRun | The case is defined but has no real-lane catalog entry; no theme/density/DPI/pixel pass is claimed. |

## Differential from prior evidence

Before this change, the real-lane JSONL recorded SV-OS-02 through SV-OS-05 as top-level `pass` even though their own details said the rows were semantic-only and did not claim real OS input, pixel, IME, or native-dock evidence. The lane now keeps those rows fail-closed as `NotRun`, stamps `service_wiring=not_production` and `receipt_origin=harness_posted`, and adds the missing SV-OS-06 row as `NotRun`. This prevents semantic evidence from being misread as webview-removal GUI-L2 evidence.

## Observability defects still blocking positive evidence

1. The pinned `ruviform-ui-gpui` runner targets OS pointer input through recorded painted bounds. In the pinned renderer, continuous controls and viz/native-slot surfaces record bounds, but `Button` and `Table` components do not; therefore `project.save`, `transport.play`, and `arrangement.table` cannot be honestly targeted without hard-coded coordinates or weakening the test.
2. `RealOsGuiTest` mounts product `ViewHost`s outside the production `NativeShell` composition. Receipts in the semantic catalog are harness-posted, not production service receipts, so even a successful bounds probe would not yet satisfy the production-receipt requirement.

No semantic/headless pass was upgraded into a real input/pixel pass. Native Plugin Dock / PD-01/02 remains out of scope for this worker.
