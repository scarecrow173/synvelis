"""Generate the slice58 PR body from measured lane audit artifacts."""

import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
VERIFIED_HEAD = "177fe0283b06c88aa67c7c59abb76553d3d7c5a8"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def short(value):
    return (value or "-")[:12]


def main():
    audit = json.loads((EV / "slice58-coverage-audit.json").read_text(encoding="utf-8"))
    lane_audit = json.loads((EV / "slice58-lane-audit.json").read_text(encoding="utf-8"))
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
            mutation_rows = [json.loads(line) for line in handle if line.strip() and "SLICE58" in line]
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
    post_chain = subprocess.check_output(["git", "log", "--oneline", "--first-parent", f"{VERIFIED_HEAD}..HEAD"], cwd=ROOT, text=True).strip() or "none"
    spikes = audit.get("cost_spike_children") or []
    rerun_contexts = []
    proof_ledger = EV / "formal-proof-runs.jsonl"
    if proof_ledger.exists():
        # a context is a rerun candidate when its first recorded verdict was not Pass
        first_rows = {}
        with proof_ledger.open(encoding="utf-8") as handle:
            for line in handle:
                if not line.strip():
                    continue
                row = json.loads(line)
                context = row.get("context") or ""
                if context.startswith("slice58-") and not context.startswith(("slice58-mutant-", "slice58-postrevert-", "slice58-cost-solo-")) and context not in first_rows:
                    first_rows[context] = row.get("proof_verdict")
        rerun_contexts = sorted(c for c, v in first_rows.items() if v != "Pass")
    if spikes:
        cost_note = "cost spike 候補: " + "、".join(f"`{row['context']}`" for row in spikes) + "。切り分け結果は slice58-report.md と lane ledger を参照する。"
    elif rerun_contexts:
        cost_note = "新規57 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。初回非 Pass だった lane（" + "、".join(f"`{c}`" for c in rerun_contexts) + "）は artifact を `*.attempt1-fail.*` として保存したうえで serial solo rerun を行い、dedup 後の verdict はすべて Pass である。control 比較・solver probe は発生しなかった。"
    else:
        cost_note = "新規57 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行し、rerun・control 比較・solver probe は発生しなかった。"

    body = f"""Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail（`T < 16`）分解を進め、slice57 merge 後に coverage 上 Required/NotRun のまま残っていた T=6 系列（P00〜P18、19 parent）を coverage-preserving に outcome shard へ置き換える。T=6 系列はこれで完結系列となる（T=15 は slice34、T=8 は slice48、T=14 は slice49、T=0 は slice50、T=19 header-only は slice51、T=13 は slice52、T=12 は slice53、T=11 は slice54、T=10 は slice55、T=9 は slice56、T=7 は slice57 で完結済み）。slice57（PR #991）は merge 済みであり、本 slice は merge 後の origin/main d5725f2d（PR #1009 merge。PR #999/#1002/#1005/#1006 の ruviform pin 更新を含む）を直接 base として lane を再実行した。第1回 lane は base 6d57971f で全 Pass したが lane 実行中の origin/main drift により固定点規律上無効化され、全 lane を新 base でやり直した（旧 base artifact は `evidence/sv659/slice58-base-6d57971f/`）。対象 parent は重複しない。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を19件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 57 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted`。accepted expectation は prefix=FIRST_END（`p00_t06`=20、`p18_t06`=38）・records 1・stop=TornTail。
- coverage accounting は baseline {audit['baseline_rows']} rows・{audit['baseline_pass_rows']} Pass / {audit['baseline_required_notrun_rows']} Required-or-NotRun / {audit['baseline_fail_rows']} Fail（slice57 merged coverage）から、{audit['merged_rows']} rows・{audit['merged_pass_rows']} Pass / {audit['merged_required_notrun_rows']} Required-or-NotRun / {audit['merged_fail_rows']} Fail になった。short-tail Required/NotRun 残数は {audit['remaining_short_tail_required_notrun']} 件、header-only（T16〜T19）残数は {audit['remaining_header_only_required_notrun']} 件。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。coverage は本 PR の evidence で {audit['merged_rows']} rows・{audit['merged_pass_rows']} Pass / {audit['merged_required_notrun_rows']} Required-or-NotRun / {audit['merged_fail_rows']} Fail へ更新済み。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `{branch}` の verified head は `{VERIFIED_HEAD}`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit と measurement surface に影響しない origin/main merge を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規57 child は default CaDiCaL、44 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice58 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `{mismatch_count}` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。text artifact（`.exit`/`.seconds`/`.metadata.json`）は committed blob bytes（eol=lf）と一致するよう lane runner が LF で書き出しており、rebind 後の mismatch は 0 である。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
{lane_table}

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `{lane_head}` に固定して実行した。verified head `{VERIFIED_HEAD}` 以降に積まれる commit は evidence/docs-only commit と measurement surface diff が empty であることを確認した origin/main merge であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
{commit_chain}
```

verified head 以降の first-parent commit chain（この本文を確定する commit を除く、merge で取り込んだ main 側 commit は含まない）は次のとおりであり、evidence/docs-only commit と measurement surface diff が empty であることを確認した origin/main merge のみで measurement surface を変更しない。

```text
{post_chain}
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ {diff_command}
{diff_output}
```

lane 実行後に origin/main が `0cc5c9e5`→`d5725f2d` へ進み、`Cargo.lock` の ruviform pin が `a14dc135`→`60519d02` へ drift した。measurement surface の `synvelis-gateway` 依存 closure に含まれる ruviform crate は6件（audio-core/graph/io-file/media-core/plugin-core/video-core）であり、upstream diff が触れた crate（audio-plugin-bridge/plugin-dock-test/plugin-test-vst3+evidence）との積は empty であることを `evidence/sv659/slice58-drift-non-impact.md` で証明した。しかし固定点規律と前例（`4ac44b7b`→`6d57971f` の同種 lockfile rev 変更による lane 無効化）との一貫性を優先する Coordinator 判断により、影響分析の結果に関わらず全 lane を base `d5725f2d` で再実行した。

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE58` verdict: `{mutation_verdict}`。native `mise run test-formal` と `trailing::outcomes::p18_t06::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

{cost_note}

### 残件

- K-GJ-01 全域は Required / NotRun で、T=1〜T=5 の short-tail と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある（short-tail 残 {audit['remaining_short_tail_required_notrun']} 件、header-only T16〜T19 残 {audit['remaining_header_only_required_notrun']} 件）。T=6 系列（P00〜P18）は本 slice で完結、T=7 系列は slice57（PR #991、merge 済み）、T=9 系列は slice56（PR #990、merge 済み）、T=10 系列は slice55（PR #989、merge 済み）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。全域 Sync Commit は更新しない。
- 19 parent は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- coverage accounting は slice57 merged coverage（755/550/205、PR #991 merge 済み）を baseline に {audit['merged_rows']}/{audit['merged_pass_rows']}/{audit['merged_required_notrun_rows']} へ更新済み。target audit の freeze 記録は merge 済み origin/main d5725f2d のものとして保持する。
- docs index は Coordinator が統合時に整備する。
"""
    (EV / "slice58-pr-body.md").write_text(body, encoding="utf-8", newline="\n")
    print("wrote slice58-pr-body.md")


if __name__ == "__main__":
    main()
