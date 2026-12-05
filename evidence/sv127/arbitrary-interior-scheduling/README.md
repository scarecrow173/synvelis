# TIM-03 arbitrary interior scheduling design rationale evidence

## 対象

- synvelis SHA: `a6b73aa427d01c880cc5bdeecf3d580bbe8bdc4b`
- branch: `docs/127-tim03-interior-scheduling-design`
- ruviform resolved rev: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- ruviform local checkout HEAD: `16844674fa2b740c1525cbb0529e73d7f223f785`（pin より新しい。調査は pinned blob を使用）
- ruviform#1040: CLOSED/COMPLETED at `2026-11-27T05:55:30Z`
- close PR: ruviform PR `#1043`, merge commit `84abc76f4674ba587482197d314005054d7bda6f`
- ancestor check: `git merge-base --is-ancestor 84abc76f... 8ed7cd7d...` exit code `0`

## 確認事実

1. production seam は command を `(command, 0)` に固定して `boundary_stage_window` へ渡す。`engine.rs:1228-1239`, `engine.rs:1298-1316`, `engine.rs:256-257`。
2. frame/boundary matrix test は valid interior rows を `unsupported-by-current-production-seam` とし、fake evidence を昇格しない。`tim03_l1_frame_boundary_matrix.rs:340-363`。
3. `RoutingControlDispatch::boundary_stage_window` は `(TransportCommand, u64)` を受け、`ProcessBoundarySession::stage_window`/`stage_plan` は arbitrary due の oracle input を持つ。一方、`dispatch_params`/`dispatch_midi` と `ParamDispatch::dispatch` は head install fixed である。`routing_control.rs:2081-2123`, `process_boundary.rs:1321-1419`, `dispatch.rs:645-647,775-789`。
4. `DispatchTraceAdapter` は report channel の single drain owner であり、receiptを先に attributing して ledger observationを trace へ投影する。generation correlation切れは `Expired` とし、generationを捏造しない。`trace.rs:352-389,902-1077`。
5. pinned ruviform control API は callback-relative `due_frames` を取り、node は callback head で `cursor.advance(due_frames)` する。drain上限は 32、plan vault capacityは 64、control queue/plan vault/report channelは bounded である。upstream `control.rs:23-53,381-424,447-461`, `node.rs:66-69,979-1040`。
6. このため pinned rev だけでは consumer が oracleした window以外への race適用を防げず、absolute due、late reject、atomic group、receipt correlation tokenが不足する。designは Synvelis側恒久workaroundを採用せず upstream contract diffを dependencyとした。

## 調査コマンドと exit code

機械可読な記録は `investigation.jsonl` を参照する。直接 `sed`/`rg`/`git show` を使った調査は read-only であり、canonical verification の代替ではない。

## canonical verification

`mise run fmt-check`: exit code 1, `InfrastructureFailure`。`cargo fmt --all -- --check` の起動時に Windows `os error 206`（filename or extension too long）が発生し、formatting verdictを構成できなかった。product failureとは断定しない。

`mise exec -- prek run --all-files`: exit code 0, `Pass`。whitespace/end-of-file/YAML/TOML/private key/UTF-8 BOM/mixed line ending/actionlint hooksが通過した。illegal Windows names hookは対象ファイルなしで skipped。

機械可読な verdict は `verification.jsonl` に記録する。branch CI observation: `gh pr checks 871 --repo scarecrow173/synvelis` は head SHA `7f888a5c2de4dd7b31bf19ca9a26117218586623` に対して `no checks reported` を返し、manual dispatch は worker gate にしないため `NotRun` として記録した。

## lease scope

`git diff --name-only` は空。untracked files は lease 内の 3 docs と `evidence/sv127/arbitrary-interior-scheduling/` だけであり、lease 外差分は 0。最終 commit 前に再確認する。

## pstack Verification verdict

design-only であり、製品実行コード・検証 harness・形式証明 artifact を変更しないため、Runtime Verification と Formal Verification は `NotApplicable`。`mise run fmt-check` と `mise exec -- prek run --all-files` は structural check として記録し、Runtime/Formal と混同しない。
