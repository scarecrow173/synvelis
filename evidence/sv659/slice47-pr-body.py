"""Generate the slice47 PR body from measured lane audit artifacts."""

import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def short(value):
    return (value or "-")[:12]


def main():
    audit = json.loads((EV / "slice47-coverage-audit.json").read_text(encoding="utf-8"))
    lane_audit = json.loads((EV / "slice47-lane-audit.json").read_text(encoding="utf-8"))
    lanes = lane_audit["lane_rows"]
    head = git("rev-parse", "HEAD")
    branch = git("branch", "--show-current")
    rows = []
    for lane in lanes:
        rows.append(
            "| `{}` | `{}` | {} | {} | `{}` | {} | {} | {} | `{}` / `{}` |".format(
                lane.get("lane_id"),
                (lane.get("canonical_command") or "-").replace("`", "'"),
                lane.get("verdict"),
                lane.get("os_arch"),
                lane.get("start_head") or "-",
                lane.get("exit_code") if lane.get("exit_code") is not None else "-",
                lane.get("evidence_class"),
                (lane.get("reason") or "-").replace("|", "\\|"),
                short(lane.get("raw_output_sha256")),
                short(lane.get("exit_artifact_sha256")),
            )
        )
    lane_table = "\n".join(rows)
    mismatch_count = lane_audit["mismatch_count"]
    mutation_rows = []
    mutation_path = EV / "mutation-runs.jsonl"
    if mutation_path.exists():
        with mutation_path.open(encoding="utf-8") as handle:
            mutation_rows = [json.loads(line) for line in handle if line.strip() and "SLICE47" in line]
    mutation = mutation_rows[-1] if mutation_rows else {}
    mutation_verdict = mutation.get("verdict", "NotRun")
    lane_heads = sorted({row.get("start_head") for row in lanes if row.get("start_head")})
    lane_head = lane_heads[0] if len(lane_heads) == 1 else "multiple"
    measurement_paths = [
        "crates/synvelis-gateway/src/journal.rs",
        "crates/synvelis-gateway/tests/formal_journal/",
        "tools/run-formal-kani.mjs",
        "mise.toml",
        "mise.ci.toml",
        "Cargo.toml",
        "Cargo.lock",
    ]
    diff_command = "git diff --name-only {}..HEAD -- {}".format(lane_head, " ".join(measurement_paths))
    diff_output = subprocess.run(
        ["git", "diff", "--name-only", f"{lane_head}..HEAD", "--", *measurement_paths],
        cwd=ROOT,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    ).stdout.strip() or "empty"
    commit_chain = subprocess.check_output(["git", "log", "--oneline", "--reverse", f"{lane_head}..HEAD"], cwd=ROOT, text=True).strip() or "none"

    body = f"""Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail 分解を進め、slice39 後に残る `p15_t00`、`p02_t08`、`p05_t14` を coverage-preserving に first outcome shard へ置き換える。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を3件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 9 child shard は `first_bad_checksum`、`first_sequence_gap`、`first_accepted` を各 parent に持つ。accepted expectation は `p15_t00`=CleanEnd/prefix 35/records 1、`p02_t08`=TornTail/prefix 22/records 1、`p05_t14`=TornTail/prefix 25/records 1。
- coverage accounting は baseline {audit['slice39_baseline_rows']} rows・{audit['slice39_baseline_pass_rows']} Pass / {audit['slice39_baseline_required_notrun_rows']} Required-or-NotRun / {audit['slice39_baseline_fail_rows']} Fail から、{audit['merged_rows']} rows・{audit['merged_pass_rows']} Pass / {audit['merged_required_notrun_rows']} Required-or-NotRun / {audit['merged_fail_rows']} Fail になった。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `{branch}` の検証対象 HEAD は `{head}`。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。
- Formal Verification: 新規9 child は default CaDiCaL、33 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice47 で solver 変更はなく、timeout/inconclusive は Pass にしない。
- session-subagent/独立 review: Pass。Orca sub-dispatch 禁止とは別に、pstack session subagent は契約上許可されるため `pstack-swe-2-1-high-ro` の read-only review を実施した。verdict は Passで、限界（raw gzip 伸長と PR 本文全文の独立確認は NotVerified、Kani/native 再実行なし）を `evidence/sv659/slice47-independent-review.md` に記録する。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `{mismatch_count}` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
{lane_table}

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `{lane_head}` に固定して実行した。evidence/docs-only commit 後の final HEAD は `{head}` であり、final HEAD で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から final HEAD までの commit chain は次のとおりである。

```text
{commit_chain}
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。

```text
$ {diff_command}
{diff_output}
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE47` verdict: `{mutation_verdict}`。native `mise run test-formal` と `trailing::outcomes::p02_t08::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### InfrastructureFailure / NotRun

今回 `mise run fmt-check` は Windows os error 206 で失敗したため InfrastructureFailure であり、proof/product failure に混同しない。`mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。mirror worktree は使用していない。未実行 lane は省略せず lane table で NotRun/Missing として扱う。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=0/T=8/T=14 に残余 parent がある。全域 Sync Commit は更新しない。
- p15_t00 は high cost risk、p02_t08/p05_t14 は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- docs index は Coordinator が統合時に整備する。
"""
    (EV / "slice47-pr-body.md").write_text(body, encoding="utf-8", newline="\n")
    print("wrote slice47-pr-body.md")


if __name__ == "__main__":
    main()
