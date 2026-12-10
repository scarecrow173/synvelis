# synvelis#953 — production automatic `OnCommit`→Render attach 検証台帳

synvelis#760 VCS-W06 残件の production lane。commit surface → 成功
receipt → `OnCommit` trigger → render job → 製品経路の観測、ならびに
Unsupported / receipt 区別を、実 Git worktree と durable bundle に
対して検証した。本台帳は Issue の受入または Close を主張しない。

## 実行条件

- 検証コード SHA: `bd847c2fb8fa35e1b507ca6644d5c19afdb8816b`
  （この SHA の後に追加される差分は `evidence/` のみ）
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
| `SV953-COMMIT-RENDER-05` CLI surface | `synvelis-cli vcs commit` が parse され commit state・trigger・receipt を envelope で返す | args parse tests 7 件 pass（required flags、committer pair、foreign flag 拒否） | Pass | [test-cli.log](test-cli.log) |
| GUI-L2（実 app window での commit→render 観測） | 実 GUI lane で同 oracle を確認 | 実 GUI lane なし | Required / NotRun | なし |
| EXT-L3（外部 transport/credential を含む push） | 実 remote への push receipt | `file:///nonexistent` の fail-closed のみ。実 credential/transport は fixture 外 | Deferred / NotRun | なし |
| OS-L1（macOS/Linux） | 同 oracle を POSIX で確認 | Windows lane のみ実施 | Required / NotRun | なし |

## 実行コマンドと結果

| command | 結果 |
| --- | --- |
| `mise run fmt-check` | Pass |
| `mise run check synvelis-project` / `synvelis-library` / `synvelis-workspace` / `synvelis-cli` | Pass（`--all-targets`） |
| `mise run lint synvelis-project` / `synvelis-library` / `synvelis-workspace` / `synvelis-cli` | Pass（warnings denied） |
| `mise run test synvelis-project` | exit 0（73 result lines、FAILED なし）[test-project.log](test-project.log) sha256 `db5fd55b…` |
| `mise run test synvelis-library` | exit 0（22 result lines、FAILED なし）[test-library.log](test-library.log) sha256 `395112dd…` |
| `mise run test synvelis-workspace` | exit 0（47 result lines、FAILED なし）[test-workspace.log](test-workspace.log) sha256 `8a48e4ae…` |
| `mise run test synvelis-cli` | exit 0（lib 8 + analyze 10 + e2e 28、FAILED なし）[test-cli.log](test-cli.log) sha256 `d08d2286…` |
| `cargo test -p synvelis-workspace --test vcs_w06_commit_render` | 4 passed / 0 failed [test-commit-render.log](test-commit-render.log) sha256 `80de40e6…` |
| `cargo test -p synvelis-cli --lib args::` | 7 passed / 0 failed（`vcs commit` parse 2 件を含む。cli suite 本体は args 追加前の tree で exit 0、追加分は test-only） |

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
