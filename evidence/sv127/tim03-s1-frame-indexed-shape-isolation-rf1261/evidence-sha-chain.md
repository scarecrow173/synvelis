# evidence SHA chain

measurement head X: `9f4f75c15954159f9b5fdd2d1054179f42fde1f3`

artifact rows were generated at X after the final measurement-surface commit. The evidence/docs commit structurally advances HEAD, so no commit can literally contain evidence whose embedded `synvelis_head` equals its own commit SHA. This is the fixed-point limitation.

measurement surface definition for this slice: `crates/**`, root/crate `Cargo.toml`, `Cargo.lock`, `.cargo/**`, `mise*.toml`, `.github/**`, `tools/**`, `ui/**`, test data and runner/fixture inputs.

Exact fixed-point check to run after the evidence commit:

```sh
git diff --name-only 9f4f75c15954159f9b5fdd2d1054179f42fde1f3..HEAD -- crates Cargo.toml Cargo.lock mise.toml mise.ci.toml .cargo .github tools ui
```

Expected output: empty. The evidence commit is evidence-only under `evidence/sv127/`. Any non-empty output would invalidate reuse of rows generated at X.

Hash rule: row artifact hashes are computed by the test from final artifact bytes at execution time. Evidence file hashes are computed after prek/hook acceptance in `evidence-sha256.txt`; hook-pre image hashes are not used.
