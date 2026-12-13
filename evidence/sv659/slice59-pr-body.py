"""Generate the slice59 PR body from measured lane audit artifacts."""

from collections import Counter
import importlib.util
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
VERIFIED_HEAD = "4463e386992d05e6338804520e58df3475bc684a"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def main():
    audit = json.loads((EV / "slice59-coverage-audit.json").read_text(encoding="utf-8"))
    lane_audit = json.loads((EV / "slice59-lane-audit.json").read_text(encoding="utf-8"))
    lanes = lane_audit["lane_rows"]
    verdicts = Counter(row.get("verdict") or "Missing" for row in lanes)
    branch = git("branch", "--show-current")

    spec = importlib.util.spec_from_file_location("slice59_finalize", EV / "slice59-finalize.py")
    finalize = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(finalize)
    regression_count = len(finalize.REGRESSION_ROWS)

    mutation_path = EV / "mutation-runs.jsonl"
    mutation_rows = []
    if mutation_path.exists():
        with mutation_path.open(encoding="utf-8") as handle:
            mutation_rows = [json.loads(line) for line in handle if line.strip() and "SLICE59" in line]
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

    proof_ledger = EV / "formal-proof-runs.jsonl"
    rerun_contexts = []
    if proof_ledger.exists():
        first_rows = {}
        with proof_ledger.open(encoding="utf-8") as handle:
            for line in handle:
                if not line.strip():
                    continue
                row = json.loads(line)
                context = row.get("context") or ""
                if context.startswith("slice59-") and not context.startswith(("slice59-mutant-", "slice59-postrevert-", "slice59-cost-solo-")) and context not in first_rows:
                    first_rows[context] = row.get("proof_verdict")
        rerun_contexts = sorted(c for c, v in first_rows.items() if v != "Pass")

    spikes = audit.get("cost_spike_children") or []
    if spikes:
        cost_note = "cost spike 候補: " + "、".join(f"`{row['context']}`" for row in spikes) + "。切り分けは slice59-report.md と lane ledger を参照。"
    elif rerun_contexts:
        cost_note = "新規60 child で cost spike は残っていない。初回非 Pass lane（" + "、".join(f"`{c}`" for c in rerun_contexts) + "）は artifact 保存後の solo rerun で Pass。control 比較・solver probe・solver 変更はない。"
    else:
        cost_note = "新規60 child で cost spike・external timeout は観測されず、rerun・control 比較・solver probe・solver 変更はなかった。"

    lane_summary = ", ".join(f"{key}={value}" for key, value in sorted(verdicts.items()))
    native_verdict = {row.get("lane_id"): row.get("verdict", "Missing") for row in lanes if (row.get("lane_id") or "").startswith("native-")}
    def nv(name):
        return native_verdict.get("native-" + name, "Missing")
    body = f"""Refs #659

## Why
K-GJ-01 の trailing fixed-length short-tail 分解で、slice58 merge 後に Required/NotRun だった T=5 系列（P00〜P19、20 parent）を outcome shard へ置き換える。T=5 系列はこれで完結するが、T=1〜T=4・T=16〜T=18・T=20〜T=24 が残るため Issue #659 は close しない。

## What changed
- `short_tail_outcomes!` macro invocation を20件追加した。helper・oracle・wire format・wire 検査順・production seam・`unwind=48` は変更しない。
- 60 child shard は各 parent の `first_bad_checksum`・`first_sequence_gap`・`first_accepted`。accepted expectation は prefix=FIRST_END（`p00_t05`=20、`p19_t05`=39）・records 1・stop=TornTail。
- coverage accounting は baseline {audit['baseline_rows']}/{audit['baseline_pass_rows']}/{audit['baseline_required_notrun_rows']}/{audit['baseline_fail_rows']}（rows/Pass/Required-or-NotRun/Fail、slice58 merged coverage）から {audit['merged_rows']}/{audit['merged_pass_rows']}/{audit['merged_required_notrun_rows']}/{audit['merged_fail_rows']} へ更新。short-tail 残 {audit['remaining_short_tail_required_notrun']} 件、header-only T16〜T19 残 {audit['remaining_header_only_required_notrun']} 件。

## Scope
編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、3件の verification docs、`evidence/sv659/`、mutation の一時的な `journal.rs` 差分だけである。`journal.rs` の恒久 diff はなく、mutation 差分は byte-exact revert 済み。solver attribute・solver 導入・runner・CI・依存・docs index の変更はない。

## Tradeoffs
T=5 系列の対象を cost risk だけで削らず、default CaDiCaL と 300秒 budget を維持した。詳細な全 lane table は 40行制約のため PR 本文へ展開せず、machine-checked な `slice59-lane-ledger.md`・`slice59-lane-audit.json`・`slice59-report.md` を正本とする。

## Blast Radius
影響は Kani harness 追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。

## Verification
- 検証: synvelis@{VERIFIED_HEAD} / Windows x64 host + WSL2 Ubuntu x86_64。VERIFIED_HEAD は lane head（40-hex）。final PR head は evidence/docs-only commit を含むため本ファイルへ自己 SHA を埋め込まず、PR headRefOid を正本とする。
- mise run fmt-check: {nv('fmt-check')}。mise run check synvelis-gateway: {nv('check')}。mise run lint synvelis-gateway: {nv('lint')}。mise run test synvelis-gateway: {nv('test')}。mise run test-formal: {nv('test-formal')}。prek: {nv('prek')}（fmt-aux: {nv('fmt-aux')}）。
- selective Kani: 新規60 child は {audit['child_pass_count']} Pass / {audit['child_fail_count']} Fail / {audit['child_notrun_count']} NotRun-or-Missing、{regression_count} regression exact filter は ledger で Pass を確認した。全 lane verdict 集計（意図的な mutation 検出 Fail を含む）は `{lane_summary}`、ledger/raw log/exit artifact の機械照合 mismatch は `{lane_audit['mismatch_count']}` 件。
- fixed-point: canonical lane は commit 済み measurement surface head `{lane_head}` で実行し、final head まで measurement surface diff は empty。mutation mutant だけが意図的な dirty-worktree measurement。exact command: `{diff_command}`; output: `{diff_output}`。
- mutation: `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE59` verdict `{mutation_verdict}`。native `mise run test-formal` と `trailing::outcomes::p19_t05::first_accepted` selective Kani で検出し、byte-exact revert 後の再 Pass を `mutation-runs.jsonl` で確認した。
- cost: {cost_note}
- 残件: T=1〜T=4 の short-tail、T=16〜T=18 の header-only、T=20〜T=24 の second-frame。coverage baseline は slice58 merged coverage（793/607/186/0、PR #1010 merge 済み）、freeze は origin/main `ebc1c1ba`。全域 Sync Commit は更新しない。

branch `{branch}`。統合検証は merge 後の対象 SHA に対する CI/Daily CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。
"""
    out = EV / "slice59-pr-body.md"
    out.write_text(body, encoding="utf-8", newline="\n")
    print(json.dumps({"path": str(out), "lines": len(body.splitlines()), "verified_head": VERIFIED_HEAD}, ensure_ascii=False))


if __name__ == "__main__":
    main()
