"""Freeze slice51 target audit and WSL workload precheck evidence."""

from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"

HEADER_CHILDREN = [
    ("first_bad_checksum", "BadChecksum", "0", "0"),
    ("first_sequence_gap", "SequenceGap", "0", "0"),
    ("accepted_bad_magic", "BadMagic", None, "1"),
    ("accepted_bad_version", "BadVersion", None, "1"),
    ("accepted_bad_reserved", "BadReserved", None, "1"),
    ("accepted_declared_length", "BadLength", None, "1"),
    ("accepted_truncated_payload_or_crc", "TornTail", None, "1"),
]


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
    precheck = "slice51 WSL live Kani workload precheck\n" + free + "---\n" + ps
    (EV / "slice51-wsl-precheck.txt").write_bytes(precheck.encode("utf-8"))

    base = git("rev-parse", "origin/main")
    head = git("rev-parse", "HEAD")
    branch = git("branch", "--show-current")
    trailing = (ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing.rs").read_text(
        encoding="utf-8"
    )
    parents = [
        {
            "parent": "trailing::p00::t19",
            "P": 0,
            "T": 19,
            "n": 39,
            "module": "p00_t19",
            "cost_risk": "medium",
        },
        {
            "parent": "trailing::p01::t19",
            "P": 1,
            "T": 19,
            "n": 40,
            "module": "p01_t19",
            "cost_risk": "medium",
        },
        {
            "parent": "trailing::p02::t19",
            "P": 2,
            "T": 19,
            "n": 41,
            "module": "p02_t19",
            "cost_risk": "medium",
        },
        {
            "parent": "trailing::p03::t19",
            "P": 3,
            "T": 19,
            "n": 42,
            "module": "p03_t19",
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
            f"trailing::outcomes::{module}::{kind}" for kind, _, _, _ in HEADER_CHILDREN
        ]
        parent["first_end"] = 20 + parent["P"]
        parent["child_expectations"] = [
            {
                "kind": kind,
                "expected_stop": stop,
                "expected_prefix": 0 if prefix == "0" else parent["first_end"],
                "expected_records": int(count),
            }
            for kind, stop, prefix, count in HEADER_CHILDREN
        ]
        parent_exists = f"t{parent['T']:02d}: {parent['T']}" in trailing
        absent = f"header_without_crc_outcomes!({module}" not in base_outcomes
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
    ]
    audit = {
        "schema": "syn.sv659.slice51-target-audit/v1",
        "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
        "base_origin_main": base,
        "expected_base_origin_main": "9d467a27f89f334a5fd0e8d7f82bf658ebb61176",
        "current_head_at_freeze": head,
        "branch_at_freeze": branch,
        "post_slice50_relevant_drift": "slice50 merge（PR #981、9d467a27）後、origin/main は 9d467a27。measurement surface（journal.rs、formal_journal tests、tools/run-formal-kani.mjs、mise/Cargo 定義）に slice50 以降の drift はない。並行 Kani slice がなければ slice50 の merge 済み coverage（557行・261 Pass / 296 Required-or-NotRun / 0 Fail）を baseline としてそのまま引き継ぐ",
        "lease_state_at_freeze": "Dispatch の編集可能範囲は synvelis-gateway tests、docs/specs、docs/designs、docs/test-specs、evidence/sv659 であり、この slice の変更対象はその範囲に収まる。mise.toml、tools/run-formal-kani.mjs、CI、依存、Cargo.lock、solver導入は変更しない",
        "worker_start_live_kani_check": "evidence/sv659/slice51-wsl-precheck.txt。WSL available memory と top RSS を freeze 時に記録する。他 Kani slice、手動 CBMC と同時実行しない",
        "coverage_baseline": {
            "rows": 557,
            "pass_rows": 261,
            "required_or_notrun_rows": 296,
            "fail_rows": 0,
            "basis": "slice50 coverage audit の merged coverage を直接使う。slice50 は K-GJ-01 short-tail T=0 系列のみを変更し、authorization/recovery 系の他行と T16〜T24 領域へ影響しないため merged coverage をそのまま baseline にする。T19 header-only 系列の残り4 parent（P00〜P03）を対象とする。新たな historical artifact correction はない",
            "remaining_short_tail_required_notrun": 213,
            "remaining_short_tail_required_notrun_by_tail": {
                "T00": 0,
                "T01": 22,
                "T02": 23,
                "T03": 22,
                "T04": 20,
                "T05": 20,
                "T06": 19,
                "T07": 17,
                "T08": 0,
                "T09": 16,
                "T10": 15,
                "T11": 14,
                "T12": 13,
                "T13": 12,
                "T14": 0,
                "T15": 0,
            },
            "header_only_remaining_required_notrun_by_tail": {
                "T16": 7,
                "T17": 7,
                "T18": 6,
                "T19": 4,
            },
            "header_only_basis": "T16〜T19 の fixed-length parent は P+T<=24 で T16=P00〜P08(9件)、T17=P00〜P07(8件)、T18=P00〜P06(7件)、T19=P00〜P05(6件)。既に Pass 側へ移ったのは T16=p00_t16 分解済み・p08_t16 直接 Pass、T17=p01_t17 分解済み、T18=p02_t18 分解済み、T19=p04_t19 分解済み・p05_t19 直接 Pass（slice18、VT 149.08861s）であり、残りは T16=7・T17=7・T18=6・T19=4。T20〜T24 の second-frame 領域は per-harness 行構造が異なり本集計の対象外",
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
            "cost_basis": "slice21/22 の Pass 済み header-only child の Verification Time は formal-proof-runs.jsonl に記録済み（p00_t16::accepted_declared_length は 40.7〜217.2s の分散、p01_t17::accepted_bad_version は 73.4〜188.7s、p02_t18/p04_t19 の module run は 125.4s/129.8s）。cost は n 単調ではなく instance-specific variance として扱う。slice50 の T=0 first_accepted は最大 149.7s",
            "target_cost_risk": "p00_t19=medium、p01_t19=medium、p02_t19=medium、p03_t19=medium",
            "solver_policy": "新規 child は default CaDiCaL 先行。slice51 でも kissat 等の solver 変更、target-local solver attribute 追加、solver 導入を全面的に禁止する。external timeout または300秒境界近傍の高 cost が出た child だけ solo rerun・Pass側control・process/RSS で切り分ける。direct --solver probe は auxiliary であり coverage に使わない",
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
        "t19_series_completion": {
            "series": "T=19 header-only (P00〜P05)",
            "decomposed_before_slice51": [
                "trailing::p04::t19 (slice21)",
            ],
            "direct_pass_before_slice51": ["trailing::p05::t19 (slice18)"],
            "remaining_before_slice51": [
                "trailing::p00::t19",
                "trailing::p01::t19",
                "trailing::p02::t19",
                "trailing::p03::t19",
            ],
            "completion_source": "slice51",
            "note": "T=15 系列は slice34、T=8 系列は slice48（PR #979 merge 済み）、T=14 系列は slice49（PR #980 merge 済み）、T=0 系列は slice50（PR #981 merge 済み）で完結済み。T=19 は本 slice の4 parent が Pass 側へ移れば P00〜P05 全件が分解済みまたは直接 Pass となり header-only 領域初の完結系列となる。ただし K-GJ-01 全域の Pass ではない",
        },
        "coverage_expectation_if_all_28_children_pass": {
            "rows": 581,
            "pass_rows": 289,
            "required_or_notrun_rows": 292,
            "fail_rows": 0,
        },
        "coverage_accounting_rule": "baseline 557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail から親4行を外し子28行を加える。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。actual verdict が期待と異なる場合は期待値を達成済みとみなさない",
        "regression_exact_filters": [
            {"label": label, "filter": flt} for label, flt in regression
        ],
        "regression_exact_filter_count": len(regression),
    }
    (EV / "slice51-target-audit.json").write_bytes(
        (json.dumps(audit, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    )
    print(
        json.dumps(
            {
                "wrote": ["slice51-target-audit.json", "slice51-wsl-precheck.txt"],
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
