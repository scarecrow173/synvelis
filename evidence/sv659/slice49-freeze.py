"""Freeze slice49 target audit and WSL workload precheck evidence."""

from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"


def sha(path):
    return hashlib.sha256((ROOT / path).read_bytes()).hexdigest().upper()


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def main():
    free = subprocess.check_output(
        ["wsl.exe", "-d", "Ubuntu", "--", "free", "-h"],
        text=True,
        stderr=subprocess.STDOUT,
    )
    ps = subprocess.check_output(
        ["wsl.exe", "-d", "Ubuntu", "--", "ps", "-eo", "pid,rss,comm,args", "--sort=-rss"],
        text=True,
        stderr=subprocess.STDOUT,
    )
    precheck = "slice49 WSL live Kani workload precheck\n" + free + "---\n" + ps
    (EV / "slice49-wsl-precheck.txt").write_text(precheck, encoding="utf-8", newline="\n")

    base = git("rev-parse", "origin/main")
    head = git("rev-parse", "HEAD")
    branch = git("branch", "--show-current")
    trailing = (ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing.rs").read_text(
        encoding="utf-8"
    )
    parents = [
        {
            "parent": "trailing::p04::t14",
            "P": 4,
            "T": 14,
            "n": 38,
            "selection_rule": "T=14 系列完了 — 上限境界からの降順残り5 parent を閉じる（P04→P00）",
            "accepted_expectation": {"stop": "TornTail", "prefix": 24, "records": 1},
            "module": "p04_t14",
            "cost_risk": "medium",
        },
        {
            "parent": "trailing::p03::t14",
            "P": 3,
            "T": 14,
            "n": 37,
            "selection_rule": "T=14 系列完了 — 上限境界からの降順残り5 parent を閉じる（P04→P00）",
            "accepted_expectation": {"stop": "TornTail", "prefix": 23, "records": 1},
            "module": "p03_t14",
            "cost_risk": "medium",
        },
        {
            "parent": "trailing::p02::t14",
            "P": 2,
            "T": 14,
            "n": 36,
            "selection_rule": "T=14 系列完了 — 上限境界からの降順残り5 parent を閉じる（P04→P00）",
            "accepted_expectation": {"stop": "TornTail", "prefix": 22, "records": 1},
            "module": "p02_t14",
            "cost_risk": "medium",
        },
        {
            "parent": "trailing::p01::t14",
            "P": 1,
            "T": 14,
            "n": 35,
            "selection_rule": "T=14 系列完了 — 上限境界からの降順残り5 parent を閉じる（P04→P00）",
            "accepted_expectation": {"stop": "TornTail", "prefix": 21, "records": 1},
            "module": "p01_t14",
            "cost_risk": "medium",
        },
        {
            "parent": "trailing::p00::t14",
            "P": 0,
            "T": 14,
            "n": 34,
            "selection_rule": "T=14 系列完了 — 上限境界からの降順残り5 parent を閉じる（P04→P00）",
            "accepted_expectation": {"stop": "TornTail", "prefix": 20, "records": 1},
            "module": "p00_t14",
            "cost_risk": "medium",
        },
    ]
    base_outcomes_bytes = subprocess.check_output(
        ["git", "show", f"{base}:crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"],
        cwd=ROOT,
    )
    base_outcomes = base_outcomes_bytes.decode("utf-8")
    base_outcomes_hash = hashlib.sha256(base_outcomes_bytes).hexdigest().upper()
    outcomes_path = Path(
        "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"
    )
    outcomes_hash = hashlib.sha256(outcomes_path.read_bytes()).hexdigest().upper()
    for parent in parents:
        module = parent["module"]
        parent["child_shards"] = [
            f"trailing::outcomes::{module}::first_bad_checksum",
            f"trailing::outcomes::{module}::first_sequence_gap",
            f"trailing::outcomes::{module}::first_accepted",
        ]
        parent_exists = f"t{parent['T']:02d}: {parent['T']}" in trailing
        absent = f"short_tail_outcomes!({module}" not in base_outcomes
        parent["target_validity"] = (
            f"source trailing fixed-length parent exists={parent_exists}; "
            f"outcome macro invocation absent={absent} at base {base[:8]}; "
            "not Pass済み・削除済み・意味変更済み at freeze"
        )

    child = [shard for parent in parents for shard in parent["child_shards"]]
    regression = [
        ("exact-len00-single", "proofs::replay_exact_len00_bounded"),
        ("exact-len01-single", "proofs::replay_exact_len01_bounded"),
        ("bad-header", "replay_partition_bad_header_bounded"),
        ("incomplete-first", "replay_partition_incomplete_first_frame_bounded"),
        ("kgj02", "encode_replay_roundtrip_bounded"),
        ("kgj03", "nonzero_seq_is_gap_bounded"),
        ("class-p00-bad-checksum", "proofs::replay_class_payload00_outcomes::bad_checksum"),
        ("regression-p11-t00-first-accepted", "trailing::outcomes::p11_t00::first_accepted"),
        ("regression-p05-t08-first-accepted", "trailing::outcomes::p05_t08::first_accepted"),
        ("regression-p08-t14-first-accepted", "trailing::outcomes::p08_t14::first_accepted"),
        ("regression-p12-t00-first-bad-checksum", "trailing::outcomes::p12_t00::first_bad_checksum"),
        ("regression-p12-t00-first-sequence-gap", "trailing::outcomes::p12_t00::first_sequence_gap"),
        ("regression-p12-t00-first-accepted", "trailing::outcomes::p12_t00::first_accepted"),
        ("slice20-representative", "trailing::outcomes::p20_t04::first_bad_checksum"),
        ("slice21-representative", "trailing::outcomes::p00_t16::accepted_declared_length"),
        ("slice22-representative", "trailing::outcomes::p01_t17::accepted_bad_version"),
        ("slice23-representative", "trailing::outcomes::p05_t07::first_sequence_gap"),
        ("slice24-representative", "trailing::outcomes::p01_t00::first_bad_checksum"),
        ("slice25-representative", "trailing::outcomes::p02_t00::first_accepted"),
        ("slice26-representative", "proofs::replay_class_payload24_outcomes::accepted"),
        ("slice27-representative", "trailing::outcomes::p03_t00::first_accepted"),
        ("slice28-representative", "trailing::outcomes::p04_t00::first_bad_checksum"),
        ("slice29-representative", "trailing::outcomes::p05_t00::first_bad_checksum"),
        ("slice30-representative", "trailing::outcomes::p06_t00::first_bad_checksum"),
        ("slice31-representative", "trailing::outcomes::p07_t00::first_bad_checksum"),
        ("slice32-representative", "trailing::outcomes::p08_t00::first_bad_checksum"),
        ("slice33-representative", "trailing::outcomes::p09_t00::first_bad_checksum"),
        ("slice34-representative", "trailing::outcomes::p10_t00::first_bad_checksum"),
        ("slice35-representative", "trailing::outcomes::p11_t00::first_bad_checksum"),
        ("slice36-representative", "trailing::outcomes::p12_t00::first_bad_checksum"),
        ("slice37-representative", "trailing::outcomes::p12_t00::first_accepted"),
        ("slice38-representative", "trailing::outcomes::p13_t00::first_bad_checksum"),
        ("slice39-representative", "trailing::outcomes::p14_t00::first_bad_checksum"),
        ("slice47-representative", "trailing::outcomes::p15_t00::first_bad_checksum"),
    ]
    audit = {
        "schema": "syn.sv659.slice49-target-audit/v1",
        "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
        "base_origin_main": base,
        "expected_base_origin_main": "70649967e96e3321e5b35b7437766929bf5351c8",
        "current_head_at_freeze": head,
        "branch_at_freeze": branch,
        "post_slice47_relevant_drift": "slice47 merge 後、origin/main は 70649967 まで進んだ。measurement surface（journal.rs、formal_journal tests、tools/run-formal-kani.mjs、mise/Cargo 定義）に slice47 以降の drift はない。並行して slice48（PR #979、T=8 系列完結の2 parent 分解）は open/unmerged であり、本 slice の base には含まれない。slice47 の merge 済み coverage（529行・219 Pass / 310 Required-or-NotRun / 0 Fail）を baseline としてそのまま引き継ぐ",
        "lease_state_at_freeze": ".devin/state/coordinator.json はこの worktree に存在しない。Dispatch の編集可能範囲は synvelis-gateway tests、docs/specs、docs/test-specs、evidence/sv659 であり、この slice の変更対象はその範囲に収まる。mise.toml、tools/run-formal-kani.mjs、CI、依存、solver導入は変更しない",
        "worker_start_live_kani_check": "evidence/sv659/slice49-wsl-precheck.txt。WSL available memory は約30 GiB、WSL top RSS 一覧に memory-heavy CBMC/Kani process はなかった。audio-lens#274、他 Kani slice、手動 CBMC と同時実行しない",
        "coverage_baseline": {
            "rows": 529,
            "pass_rows": 219,
            "required_or_notrun_rows": 310,
            "fail_rows": 0,
            "basis": "slice47 coverage audit の merged coverage を直接使う。slice47 は K-GJ-01 short-tail のみを変更し、authorization/recovery 系の他行へ影響しないため merged coverage をそのまま baseline にする。slice48（PR #979、T=8 残り2 parent）は open/unmerged であり本 baseline に含まれないため、T08=2 のままである。新たな historical artifact correction はない",
            "remaining_short_tail_required_notrun": 227,
            "remaining_short_tail_required_notrun_by_tail": {
                "T00": 7,
                "T01": 22,
                "T02": 23,
                "T03": 22,
                "T04": 20,
                "T05": 20,
                "T06": 19,
                "T07": 17,
                "T08": 2,
                "T09": 16,
                "T10": 15,
                "T11": 14,
                "T12": 13,
                "T13": 12,
                "T14": 5,
                "T15": 0,
            },
        },
        "targets": parents,
        "child_shard_freeze": child,
        "accepted_oracle_invariants": [
            "payload equality",
            "verified prefix replay",
            "record bounds",
            "record count",
            "seq0",
            "StopReason",
            "prefix length",
        ],
        "regression_filters": {
            "len00_single": "proofs::replay_exact_len00_bounded",
            "len01_single": "proofs::replay_exact_len01_bounded",
            "leading_header_rejection": "replay_partition_bad_header_bounded",
            "leading_incomplete_first_frame": "replay_partition_incomplete_first_frame_bounded",
            "kgj02": "encode_replay_roundtrip_bounded",
            "kgj03": "nonzero_seq_is_gap_bounded",
            "class_outcome_representative": "proofs::replay_class_payload00_outcomes::bad_checksum",
            "accepted_representatives": [
                "trailing::outcomes::p11_t00::first_accepted",
                "trailing::outcomes::p05_t08::first_accepted",
                "trailing::outcomes::p08_t14::first_accepted",
            ],
            "p12_solver_boundary_regression": [
                "trailing::outcomes::p12_t00::first_bad_checksum",
                "trailing::outcomes::p12_t00::first_sequence_gap",
                "trailing::outcomes::p12_t00::first_accepted",
            ],
            "slice20_39_representatives": {
                label.split("-")[0]: flt for label, flt in regression[13:33]
            },
            "slice47_representative": "trailing::outcomes::p15_t00::first_bad_checksum",
            "legacy_grouped_filters_not_pass_if_multi_match": [
                "replay_exact_len0",
                "replay_exact_len1",
            ],
        },
        "cost_budget": {
            "canonical_selective_kani_verification_seconds_max": 300,
            "runner_external_cbmc_process_budget_seconds": 300,
            "jobs": 1,
            "serial": True,
            "cost_basis": "slice47 freeze 時点の集計（slice19〜47 の Pass 済み first_accepted の Verification Time は formal-proof-runs.jsonl に記録済み。直近の T=14 系列は p10_t14=124.9s、p09_t14=82.9s、p08_t14=95.4s、p07_t14=68.7s、p06_t14=70.9s、p05_t14=62.1〜108.4s）を引き継ぐ。本 slice の5 parent は n=34〜38 で、実行済み T14 parent の最小 n=39 を下回る。cost は n 単調ではなく instance-specific variance として扱う",
            "target_cost_risk": "p04_t14=medium、p03_t14=medium、p02_t14=medium、p01_t14=medium、p00_t14=medium",
            "solver_policy": "新規 child は default CaDiCaL 先行。slice49 でも kissat 等の solver 変更、target-local solver attribute 追加、solver 導入を全面的に禁止する。external timeout または300秒境界近傍の高 cost が出た child だけ solo rerun・Pass側control・process/RSS で切り分ける。direct --solver probe は auxiliary であり coverage に使わない",
        },
        "canonical_auxiliary_boundary": {
            "canonical": "KANI_PACKAGE=synvelis-gateway KANI_HARNESS=<exact filter> KANI_JOBS=1 mise run test-formal-kani",
            "auxiliary": "direct cargo/kani、--solver probe、verbose log、GOTO symbol map、staged proof-only variant。coverage や canonical verdict にしない",
            "pass_rule": "exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log に VERIFICATION:- SUCCESSFUL、Kani Verification Time 300秒以内をすべて満たす場合だけ Pass",
        },
        "hashes_at_freeze": {
            "journal_rs_sha256": sha(Path("crates/synvelis-gateway/src/journal.rs")),
            "main_rs_sha256": sha(Path("crates/synvelis-gateway/tests/formal_journal/main.rs")),
            "trailing_rs_sha256": sha(
                Path("crates/synvelis-gateway/tests/formal_journal/trailing.rs")
            ),
            "outcomes_rs_sha256": sha(
                Path("crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs")
            ),
            "frame_outcome_rs_sha256": sha(
                Path("crates/synvelis-gateway/tests/formal_journal/frame_outcome.rs")
            ),
        },
        "frozen_before_proof_code_change": outcomes_hash == base_outcomes_hash,
        "t14_series_completion": {
            "series": "T=14 (P00〜P10)",
            "decomposed_before_slice49": "P05〜P10（6 parent）",
            "remaining_before_slice49": ["trailing::p04::t14", "trailing::p03::t14", "trailing::p02::t14", "trailing::p01::t14", "trailing::p00::t14"],
            "completion_source": "slice49",
            "note": "T=15 系列は slice34、T=8 系列は slice48（open/unmerged の PR #979）で完結済みまたは完結予定。T=14 は本 slice の5 parent が Pass 側へ移れば P00〜P10 全件が分解済みとなり系列完了。ただし K-GJ-01 全域の Pass ではない",
        },
        "coverage_expectation_if_all_15_children_pass": {
            "rows": 539,
            "pass_rows": 234,
            "required_or_notrun_rows": 305,
            "fail_rows": 0,
        },
        "coverage_accounting_rule": "baseline 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail から親5行を外し子15行を加える。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。actual verdict が期待と異なる場合は期待値を達成済みとみなさない",
        "regression_exact_filters": [
            {"label": label, "filter": flt} for label, flt in regression
        ],
        "regression_exact_filter_count": len(regression),
    }
    (EV / "slice49-target-audit.json").write_text(
        json.dumps(audit, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    print(
        json.dumps(
            {
                "wrote": ["slice49-target-audit.json", "slice49-wsl-precheck.txt"],
                "regression_count": len(regression),
                "base": base,
                "head": head,
                "branch": branch,
            },
            ensure_ascii=False,
        )
    )


if __name__ == "__main__":
    main()
