# synvelis#953 — production automatic `OnCommit`→Render attach 検証台帳

synvelis#760 VCS-W06 残件の production lane。commit surface → 成功
receipt → `OnCommit` trigger → render job → 製品経路の観測、ならびに
Unsupported / receipt 区別を、実 Git worktree と durable bundle に
対して検証した。本台帳は Issue の受入または Close を主張しない。

## 実行条件

- 検証実行 head: `879e7d656db0ea0e03fb350425a0c474635c8294`
  （全コマンドをこの head の working tree で実行。`exits.txt` の
  `run_head` が正本。この head 以降の差分は `evidence/` のみで、
  `crates/` 以下に変更はない）
- 検証コード SHA: `bd847c2fb8fa35e1b507ca6644d5c19afdb8816b`
  （実装 commit。`879e7d65` との差分は evidence/docs のみ）
- Ruviform 解決 SHA: `e1fea42a`（`Cargo.lock` 解決 rev）
- OS/arch: `Microsoft Windows [Version 10.0.26300.10248]` / `X64`
- 工具: Rust `1.99.1`、Git `2.54.0.windows.1`、mise 管理 toolchain、
  default features
- Assurance level: Example Tested。実 `git` CLI の temp repository、
  `DirectoryBundleStore` の durable HEAD snapshot、実
  `GitVcsProvider` write path、production `JobScheduler` ports を使う。
  render backend は未配線のため job は fail-closed
  `UnavailableExecutor` で `Failed`/`Unsupported` に終端する —
  pipeline 自体は production、backend 不在は typed receipt で正直に
  報告される。

## Case verdict

| Case | 期待 | 観測 | verdict | log |
| --- | --- | --- | --- | --- |
| `SV953-COMMIT-RENDER-01` commit→job | `on-commit` 宣言済み project の commit 成功で `CommitEvent::Committed` が `TriggerOutcome::Job` に route され、job が terminal view + 両 receipt stream で観測できる。commit OID は `git rev-parse HEAD` と一致 | commit OID=`HEAD` 一致、`triggers[0].event="committed"`/`outcome` に `Job`、job `Failed`/`JobFailureReason::Unsupported`、job receipts に `OnCommit` provenance と commit SHA | Pass | [test-commit-render.log](test-commit-render.log) |
| `SV953-COMMIT-RENDER-02` policy gate | `on-commit` 未宣言では default policy が trigger を無効化し job を生成しない | commit は成功するが `outcome="Inert"`、`job=None`、`job_receipts` 空 | Pass | 同上 |
| `SV953-COMMIT-RENDER-03` Unsupported | 非 repository bundle では型付き `Unsupported`、一切の mutation なし、job なし | `CommitEvent::Unsupported` → `TriggerOutcome::Unsupported{capability:"vcs-commit"}`、`ExternalReceipt::CommitUnsupported`、`main.json` 未作成 | Pass | 同上 |
| `SV953-COMMIT-RENDER-04` receipt 分離 | push 失敗は `CommitPushFailed` external receipt に留まり commit と render attach を revoke しない。render 失敗は job receipt stream の `Failed`/`Unsupported` に留まる | `triggers=[committed, push-failed]`、external stream に `CommitPushFailed{oid}`、job は独立に `Failed`/`Unsupported` で終端 | Pass | 同上 |
| `SV953-COMMIT-RENDER-05` CLI surface | `synvelis-cli vcs commit` が parse され commit state・trigger・receipt を envelope で返す | `mise run test synvelis-cli` の lib 10 tests（`parses_vcs_commit`/`rejects_bad_vcs_commit_invocations` を含む）+ `mise run test synvelis-cli --lib args::` 7 pass | Pass | [test-synvelis-cli.log](test-synvelis-cli.log), [test-cli-args.log](test-cli-args.log) |
| GUI-L2（実 app window での commit→render 観測） | 実 GUI lane で同 oracle を確認 | 実 GUI lane なし | Required / NotRun | なし |
| EXT-L3（外部 transport/credential を含む push） | 実 remote への push receipt | `file:///nonexistent` の fail-closed のみ。実 credential/transport は fixture 外 | Deferred / NotRun | なし |
| OS-L1（macOS/Linux） | 同 oracle を POSIX で確認 | Windows lane のみ実施 | Required / NotRun | なし |

## 実行コマンドと結果

全コマンドを検証実行 head `879e7d656db0ea0e03fb350425a0c474635c8294`
の working tree で実行した。exit code の正本は
[exits.txt](exits.txt)（全 15 件 exit=0）。各 raw log の SHA-256 は
次表のとおり（64 hex 完全表記）。

| command | exit | raw log | SHA-256 |
| --- | --- | --- | --- |
| `mise run fmt-check` | 0 | [fmt-check.log](fmt-check.log) | `e047054ca91f0b1d77ea02ad2c4402729d93d24eea98adcbab9831feb60f09dc` |
| `mise run check synvelis-project` | 0 | [check-synvelis-project.log](check-synvelis-project.log) | `e337f22b64581a2958eea2bfc002c7bc0efce64e30d99f817eb5e0ee33dbc404` |
| `mise run check synvelis-library` | 0 | [check-synvelis-library.log](check-synvelis-library.log) | `8d610e8bd81667c4347f6c5ee2379ad4c1acd3c7a14ff3961826e37155beb0dc` |
| `mise run check synvelis-workspace` | 0 | [check-synvelis-workspace.log](check-synvelis-workspace.log) | `949094d07d86c0cbb472cd8ab80addf1261ef3ffb9f34dbf65af6ccc86bc947f` |
| `mise run check synvelis-cli` | 0 | [check-synvelis-cli.log](check-synvelis-cli.log) | `62399ce5a3309e69934d6d9c00c0082a8e97738953a5080cce3715e83169cb36` |
| `mise run lint synvelis-project` | 0 | [lint-synvelis-project.log](lint-synvelis-project.log) | `e50ce28bacfc76adc53680714db9826dca7f0721a6d5b734b4886cd6ae6d46e5` |
| `mise run lint synvelis-library` | 0 | [lint-synvelis-library.log](lint-synvelis-library.log) | `ae74c7464bf8feabed2aa8c7229e5d93acc9ac4ed747d747b7d898b747c2e512` |
| `mise run lint synvelis-workspace` | 0 | [lint-synvelis-workspace.log](lint-synvelis-workspace.log) | `379e133db75d594b83e36eb391f0e39fa93e1c27f3405c407b83e075d4122ea2` |
| `mise run lint synvelis-cli` | 0 | [lint-synvelis-cli.log](lint-synvelis-cli.log) | `ebcd22b92d670bb14867aa26a77c26bafead1178bf8ef82944c491e0040defb8` |
| `mise run test synvelis-project` | 0 | [test-synvelis-project.log](test-synvelis-project.log) | `09223da61ce9699b085f29d996d4fed113cf1ee2823f2e8e97f56ec8f260fa2f` |
| `mise run test synvelis-library` | 0 | [test-synvelis-library.log](test-synvelis-library.log) | `e257bc207a5ebb4068e11afd869908637ca7463e5040c52d56c00aee47ce1283` |
| `mise run test synvelis-workspace` | 0 | [test-synvelis-workspace.log](test-synvelis-workspace.log) | `86aed765b7d00585f551312b2974710b7c3dde7a8d35230b3755ff9b5c61a995` |
| `mise run test synvelis-cli` | 0 | [test-synvelis-cli.log](test-synvelis-cli.log) | `7e9ccee2971462b618781b4f9e05bad280e0cf4a7087fecc8b354be79bf3cb6f` |
| `mise run test synvelis-workspace --test vcs_w06_commit_render` | 0 | [test-commit-render.log](test-commit-render.log) | `66de9a34a3adbbc4aefbc2813195ce649a4e9bd063aed9ec109fdc05540b803f` |
| `mise run test synvelis-cli --lib args::` | 0 | [test-cli-args.log](test-cli-args.log) | `b2e55cad0f044fb141deef41f6cb3b6608e7f914f014df49294a2359aac3a046` |

`test-synvelis-cli.log` の lib unittest は 10 passed（`parses_vcs_commit`
・`rejects_bad_vcs_commit_invocations` を含む最終 head のコード）。
`test-commit-render.log` は 4 passed / 0 failed。
`test-cli-args.log` は `args::` filter で 7 passed / 0 failed。

`mise run test-rt` / `mise run check-headless-deps` は RT/headless
依存に変更がないため未実施。

## 製品経路の形

- `synvelis_workspace::vcs_commit::run_commit_surface` が commit
  surface の正本: durable `DirectoryBundleStore` HEAD → worktree
  `main.json` refresh → `apply_stage` → `CommitIntent` →
  `provider.commit` → `CommitOutcome` ごとの typed `CommitEvent` を
  `render_request_report` 経由で production `JobScheduler` に投入。
- `JobSystem::for_commit_surface` が production `SchedulerPorts`
  （project-declared `PolicyResolver`、scope `ScopeDemandResolver`、
  default `RenderSettingsProbe`、`InMemoryArtifactStore` +
  `UnavailableExecutor`）を組み立てる。
- `synvelis-cli vcs commit --project <bundle> --message <msg>
  --author-name <n> --author-email <e> [--committer-*] [--remote <r>]`
  が同一路を envelope（`commit.state`/`outcome`/`oid`、`triggers`、
  `job`、`job_receipts`、`external_receipts`）で観測可能にする。
