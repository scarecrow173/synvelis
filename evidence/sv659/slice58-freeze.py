"""Freeze slice58 target audit and WSL workload precheck evidence."""

from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"

SHORT_TAIL_CHILDREN = [
    ("first_bad_checksum", "BadChecksum", "0", "0"),
    ("first_sequence_gap", "SequenceGap", "0", "0"),
    ("first_accepted", "TornTail", None, "1"),
]

STACKED_BASE = "d5725f2d3482d81b94cef99b88d9b400518247da"


def sha(path):
    return hashlib.sha256((ROOT / path).read_bytes()).hexdigest().upper()


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def module_block(trailing, module):
    marker = f"mod {module}"
    start = trailing.index(marker)
    nxt = trailing.find("\nmod ", start + 1)
    return trailing[start:] if nxt == -1 else trailing[start:nxt]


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
    precheck = "slice58 WSL live Kani workload precheck\n" + free + "---\n" + ps
    (EV / "slice58-wsl-precheck.txt").write_bytes(precheck.encode("utf-8"))

    base = git("rev-parse", "HEAD")
    origin_main = git("rev-parse", "origin/main")
    head = git("rev-parse", "HEAD")
    branch = git("branch", "--show-current") or "detached (slice58 freeze at stacked base; lanes run on scarecrow173/sv659-slice58)"
    trailing = (ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing.rs").read_text(
        encoding="utf-8"
    )
    parents = [
        {
            "parent": f"trailing::p{p:02d}::t06",
            "P": p,
            "T": 6,
            "n": 20 + p + 6,
            "selection_rule": "T=6 系列の残り19 parent を上限側から降順で閉じる（P18→P00）",
            "accepted_expectation": {
                "stop": "TornTail",
                "prefix": 20 + p,
                "records": 1,
            },
            "module": f"p{p:02d}_t06",
            "cost_risk": "medium",
        }
        for p in range(18, -1, -1)
    ]
    base_outcomes_bytes = subprocess.check_output(
        ["git", "show", f"{base}:crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"],
        cwd=ROOT,
    )
    base_outcomes = base_outcomes_bytes.decode("utf-8")
    outcomes_path = Path(
        "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"
    )
    outcomes_hash = hashlib.sha256(outcomes_path.read_bytes()).hexdigest().upper()
    for parent in parents:
        module = parent["module"]
        parent["child_shards"] = [
            f"trailing::outcomes::{module}::{kind}" for kind, _, _, _ in SHORT_TAIL_CHILDREN
        ]
        parent_exists = f"t06: 6" in module_block(trailing, f"p{parent['P']:02d}")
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
        ("slice48-representative", "trailing::outcomes::p01_t08::first_bad_checksum"),
        ("slice49-representative", "trailing::outcomes::p04_t14::first_bad_checksum"),
        ("slice50-representative", "trailing::outcomes::p22_t00::first_accepted"),
        ("slice51-representative", "trailing::outcomes::p03_t19::accepted_declared_length"),
        ("slice52-representative", "trailing::outcomes::p11_t13::first_accepted"),
        ("slice53-representative", "trailing::outcomes::p12_t12::first_accepted"),
        ("slice54-representative", "trailing::outcomes::p13_t11::first_accepted"),
        ("slice55-representative", "trailing::outcomes::p14_t10::first_accepted"),
        ("slice56-representative", "trailing::outcomes::p15_t09::first_accepted"),
        ("slice57-representative", "trailing::outcomes::p17_t07::first_accepted"),
    ]
    audit = {
        "schema": "syn.sv659.slice58-target-audit/v1",
        "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
        "base_origin_main": origin_main,
        "stacked_base_head": base,
        "expected_base_head": STACKED_BASE,
        "current_head_at_freeze": head,
        "branch_at_freeze": branch,
        "post_slice57_relevant_drift": "slice57（PR #991、T=7 系列）は merge 済みである。origin/main は d5725f2d（PR #1009 merge）で、間に PR #999（ruviform pin a14dc135）・#1002（c7f9ed8d）・#1005（050e469b）・#1006（60519d02）の rev 更新と SMF/import-races 系 feature merge を含む。本 slice の第1回 lane は base 6d57971f で全て Pass したが、lane 実行中に origin/main が 0cc5c9e5→d5725f2d へ進み Cargo.lock（measurement surface 内）が drift した。drift non-impact 証明（slice58-drift-non-impact.md、closure 6 crate ∩ upstream diff 3 crate = empty）を作成したが、Coordinator は固定点規律と前例（4ac44b7b→6d57971f の同種 lockfile rev 変更による lane 無効化）との一貫性を優先し、全 lane の再実行を指示した。第1回 base の artifact は slice58-base-6d57971f/ へ退避し、本 freeze は rebase 後の merge 済み main d5725f2d を直接 base として実施する。coverage baseline は slice57 coverage audit の merged coverage（755行・550 Pass / 205 Required-or-NotRun / 0 Fail、PR #991 時点）を直接使う。journal.rs、formal_journal tests、tools/run-formal-kani.mjs、mise 定義に slice57 merge 以降の drift はなく、Cargo.lock のみが rev 更新で変化した。並行 Kani slice がなければ slice57 の coverage を baseline としてそのまま引き継ぐ",
        "lease_state_at_freeze": "Dispatch の編集可能範囲は synvelis-gateway tests、docs/specs、docs/designs、docs/test-specs、evidence/sv659 であり、この slice の変更対象はその範囲に収まる。mise.toml、tools/run-formal-kani.mjs、CI、依存、Cargo.lock、solver導入は変更しない",
        "worker_start_live_kani_check": "evidence/sv659/slice58-wsl-precheck.txt。WSL available memory と top RSS を freeze 時に記録する。他 Kani slice、手動 CBMC と同時実行しない",
        "coverage_baseline": {
            "rows": 755,
            "pass_rows": 550,
            "required_or_notrun_rows": 205,
            "fail_rows": 0,
            "basis": "slice57 coverage audit の merged coverage（PR #991 時点）を直接使う。slice57 は K-GJ-01 short-tail T=7 系列のみを変更し、authorization/recovery 系の他行と short-tail T1〜T6 領域へ影響しないため merged coverage をそのまま baseline にする。T6 short-tail 系列の残り19 parent（P00〜P18、全件未解決）を対象とする。新たな historical artifact correction はない",
            "remaining_short_tail_required_notrun": 126,
            "remaining_short_tail_required_notrun_by_tail": {
                "T00": 0,
                "T01": 22,
                "T02": 23,
                "T03": 22,
                "T04": 20,
                "T05": 20,
                "T06": 19,
                "T07": 0,
                "T08": 0,
                "T09": 0,
                "T10": 0,
                "T11": 0,
                "T12": 0,
                "T13": 0,
                "T14": 0,
                "T15": 0,
            },
            "header_only_remaining_required_notrun_by_tail": {
                "T16": 7,
                "T17": 7,
                "T18": 6,
                "T19": 0,
            },
            "header_only_basis": "T16〜T19 の fixed-length parent は P+T<=24 で T16=P00〜P08(9件)、T17=P00〜P07(8件)、T18=P00〜P06(7件)、T19=P00〜P05(6件)。既に Pass 側へ移ったのは T16=p00_t16 分解済み・p08_t16 直接 Pass、T17=p01_t17 分解済み、T18=p02_t18 分解済み、T19=p00〜p04_t19 分解済み・p05_t19 直接 Pass（slice18、slice51）であり、残りは T16=7・T17=7・T18=6・T19=0。T20〜T24 の second-frame 領域は per-harness 行構造が異なり本集計の対象外",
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
            "slice48_representative": "trailing::outcomes::p01_t08::first_bad_checksum",
            "slice49_representative": "trailing::outcomes::p04_t14::first_bad_checksum",
            "slice50_representative": "trailing::outcomes::p22_t00::first_accepted",
            "slice51_representative": "trailing::outcomes::p03_t19::accepted_declared_length",
            "slice52_representative": "trailing::outcomes::p11_t13::first_accepted",
            "slice53_representative": "trailing::outcomes::p12_t12::first_accepted",
            "slice54_representative": "trailing::outcomes::p13_t11::first_accepted",
            "slice55_representative": "trailing::outcomes::p14_t10::first_accepted",
            "slice56_representative": "trailing::outcomes::p15_t09::first_accepted",
            "slice57_representative": "trailing::outcomes::p17_t07::first_accepted",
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
            "cost_basis": "slice48〜57 の Pass 済み short-tail/header-only child の Verification Time は formal-proof-runs.jsonl に記録済み（T=0 first_accepted は最大 149.7s、T=19 header-only は最大 254.4s、T=13 first_accepted は最大 87.3s、T=12 first_accepted は最大 122.6s、T=11 first_accepted は最大 92.7s、T=10 first_accepted は最大実測値を slice55 evidence に記録、T=9 first_accepted は最大実測値を slice56 evidence に記録、T=7 first_accepted は最大実測値を slice57 evidence に記録）。cost は n 単調ではなく instance-specific variance として扱う。slice58 の T=6 は n=26〜44 で既分解系列と同じ上限を持つ",
            "target_cost_risk": "p18_t06=medium、p17_t06=medium、p16_t06=medium、p15_t06=medium、p14_t06=medium、p13_t06=medium、p12_t06=medium、p11_t06=medium、p10_t06=medium、p09_t06=medium、p08_t06=medium、p07_t06=medium、p06_t06=medium、p05_t06=medium、p04_t06=medium、p03_t06=medium、p02_t06=medium、p01_t06=medium、p00_t06=medium",
            "solver_policy": "新規 child は default CaDiCaL 先行。slice58 でも kissat 等の solver 変更、target-local solver attribute 追加、solver 導入を全面的に禁止する。external timeout または300秒境界近傍の高 cost が出た child だけ solo rerun・Pass側control・process/RSS で切り分ける。direct --solver probe は auxiliary であり coverage に使わない",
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
        "frozen_before_proof_code_change": hashlib.sha256(
            base_outcomes_bytes
        ).hexdigest().upper()
        == outcomes_hash,
        "t06_series_completion": {
            "series": "T=6 short-tail (P00〜P18)",
            "decomposed_before_slice58": [],
            "direct_pass_before_slice58": [],
            "remaining_before_slice58": [
                f"trailing::p{p:02d}::t06"
                for p in range(18, -1, -1)
            ],
            "completion_source": "slice58",
            "note": "T=15 系列は slice34、T=8 系列は slice48（PR #979 merge 済み）、T=14 系列は slice49（PR #980 merge 済み）、T=0 系列は slice50（PR #981 merge 済み）、T=19 header-only 系列は slice51（PR #984 merge 済み）、T=13 系列は slice52（PR #985 merge 済み）、T=12 系列は slice53（PR #987 merge 済み）、T=11 系列は slice54（PR #988 merge 済み）、T=10 系列は slice55（PR #989 merge 済み）、T=9 系列は slice56（PR #990 merge 済み）、T=7 系列は slice57（PR #991 merge 済み）で完結済み。T=6 は P00〜P18 の19件すべてが未解決であり、本 slice の19 parent が Pass 側へ移れば P00〜P18 全件が分解済みとなり short-tail 領域の完結系列となる。ただし K-GJ-01 全域の Pass ではない",
        },
        "coverage_expectation_if_all_57_children_pass": {
            "rows": 793,
            "pass_rows": 607,
            "required_or_notrun_rows": 186,
            "fail_rows": 0,
        },
        "coverage_accounting_rule": "baseline 755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail から親19行を外し子57行を加える。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。actual verdict が期待と異なる場合は期待値を達成済みとみなさない",
        "regression_exact_filters": [
            {"label": label, "filter": flt} for label, flt in regression
        ],
        "regression_exact_filter_count": len(regression),
    }
    (EV / "slice58-target-audit.json").write_bytes(
        (json.dumps(audit, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    )
    print(
        json.dumps(
            {
                "wrote": ["slice58-target-audit.json", "slice58-wsl-precheck.txt"],
                "regression_count": len(regression),
                "base": base,
                "origin_main": origin_main,
                "branch": branch,
            },
            ensure_ascii=False,
        )
    )


if __name__ == "__main__":
    main()
