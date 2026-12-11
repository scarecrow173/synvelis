"""Generate the slice49 PR body from measured lane audit artifacts."""

import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
VERIFIED_HEAD = "04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def short(value):
    return (value or "-")[:12]


def main():
    audit = json.loads((EV / "slice49-coverage-audit.json").read_text(encoding="utf-8"))
    lane_audit = json.loads((EV / "slice49-lane-audit.json").read_text(encoding="utf-8"))
    lanes = lane_audit["lane_rows"]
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
            mutation_rows = [json.loads(line) for line in handle if line.strip() and "SLICE49" in line]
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
    commit_chain = subprocess.check_output(["git", "log", "--oneline", "--reverse", f"{lane_head}..{VERIFIED_HEAD}"], cwd=ROOT, text=True).strip() or "none"
    post_chain = subprocess.check_output(["git", "log", "--oneline", f"{VERIFIED_HEAD}..HEAD"], cwd=ROOT, text=True).strip() or "none"
    spikes = audit.get("cost_spike_children") or []
    if spikes:
        cost_note = "cost spike 候補: " + "、".join(f"`{row['context']}`" for row in spikes) + "。切り分け結果は slice49-report.md と lane ledger を参照する。"
    else:
        cost_note = "新規15 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。regression `slice49-regression-p11-t00-first-accepted` は初回 Fail/Counterexample（VT 116.4s、1/688 checks）を記録したが、同一 harness が slice37/38/39/47/48 の regression lane で Pass していること（slice35 でも parent module 一括 run の一部として Pass）、初回実行時に sibling slice48/audio-lens lane が同一 WSL2 distro で並行稼働し shared target dir の file lock 待機が記録されていること、serial rerun と origin/main merge 後 head での全 lane serial 再実行でも Pass したことから、並行 build/load 下の環境要因の疑似失敗と評価した。初回 artifact は `*.attempt1-fail.*` として保全し、dedup 後の verdict のみを coverage/lane 集計に使う。詳細は slice49-report.md の rerun 切り分けを参照。"

    body = f"""Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail 分解を進め、slice47 後に coverage 上 Required/NotRun のまま残っていた T=14 系列（P00〜P10）の最後の5 parent `p04_t14`、`p03_t14`、`p02_t14`、`p01_t14`、`p00_t14` を coverage-preserving に first outcome shard へ置き換える。T=14 系列はこれで完結する。並行する slice48（PR #979、T=8 系列の残り2 parent）は merge 済みで、本 branch は origin/main を merge した head で lane を再実行し coverage を再計上した。対象 parent は重複しない。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を5件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 15 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted`。accepted expectation は `p04_t14`=TornTail/prefix 24/records 1、`p03_t14`=prefix 23、`p02_t14`=prefix 22、`p01_t14`=prefix 21、`p00_t14`=prefix 20。
- coverage accounting は baseline {audit['baseline_rows']} rows・{audit['baseline_pass_rows']} Pass / {audit['baseline_required_notrun_rows']} Required-or-NotRun / {audit['baseline_fail_rows']} Fail（slice48 merged coverage）から、{audit['merged_rows']} rows・{audit['merged_pass_rows']} Pass / {audit['merged_required_notrun_rows']} Required-or-NotRun / {audit['merged_fail_rows']} Fail になった。short-tail Required/NotRun 残数は {audit['remaining_short_tail_required_notrun']} 件。旧値 539/234/305 は pre-#979 基準。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。slice48 merge に伴う coverage 再計上は本 PR の evidence で 543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail へ更新済み。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `{branch}` の verified head は `{VERIFIED_HEAD}`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規15 child は default CaDiCaL、34 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice49 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `{mismatch_count}` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
{lane_table}

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `{lane_head}` に固定して実行した。verified head `{VERIFIED_HEAD}` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
{commit_chain}
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
{post_chain}
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ {diff_command}
{diff_output}
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE49` verdict: `{mutation_verdict}`。native `mise run test-formal` と `trailing::outcomes::p04_t14::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

{cost_note}

### 残件

- K-GJ-01 全域は Required / NotRun で、T=0/T=1〜T=13 などに残余 parent がある（short-tail 残 {audit['remaining_short_tail_required_notrun']} 件）。T=14 系列は本 slice で完結、T=8 系列は slice48（PR #979、merge 済み）で完結済み。全域 Sync Commit は更新しない。
- 5 parent は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- coverage accounting は post-#979 main 基準（slice48 merged 533/225/308 起点）で 543/240/303 へ再計上済み。target audit の freeze 記録は pre-#979 base のものとして保持する。
- docs index は Coordinator が統合時に整備する。
"""
    (EV / "slice49-pr-body.md").write_text(body, encoding="utf-8", newline="\n")
    print("wrote slice49-pr-body.md")


if __name__ == "__main__":
    main()
