# evidence SHA chain

measurement head X: `7a8f150c8b63381ad409b5c999d2f34ac86fa7ef`（origin/main `70649967` merge commit。全 64 lanes をこの head で実行）

artifact rows were generated at X during the lane runs. The evidence/docs commit structurally advances HEAD, so no commit can literally contain evidence whose embedded `synvelis_sha` equals its own commit SHA. This is the fixed-point limitation.

measurement surface definition for this slice: `crates/**`, root/crate `Cargo.toml`, `Cargo.lock`, `.cargo/**`, `mise*.toml`, `.github/**`, `tools/**`, `ui/**`, test data and runner/fixture inputs.

Exact fixed-point check to run after the evidence commit:

```sh
git diff --name-only 7a8f150c8b63381ad409b5c999d2f34ac86fa7ef..HEAD -- crates Cargo.toml Cargo.lock mise.toml mise.ci.toml .cargo .github tools ui
```

Expected output: empty. The evidence commit is evidence-only under `evidence/sv127/` plus the regenerated s1 lane rows at `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{vst3,clap}.jsonl` (lane output artifacts bound to X, not measurement-surface inputs). Any non-empty output under the listed measurement-surface paths would invalidate reuse of rows generated at X.

Hash rule: row artifact hashes are computed by the test from final artifact bytes at execution time. Evidence file hashes are computed after prek/hook acceptance in `evidence-sha256.txt`; hook-pre image hashes are not used.
