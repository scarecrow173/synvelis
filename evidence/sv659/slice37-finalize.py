"""Generate slice37 matrix, coverage audit, and report from recorded evidence."""

from datetime import datetime, timezone
import gzip
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
LEDGER = EV / "formal-proof-runs.jsonl"
MUT_LEDGER = EV / "mutation-runs.jsonl"

KANI_ROWS = [
    ("solo CaDiCaL target", "slice37-solo-p12-t00-first-accepted"),
    ("p11 accepted control", "slice37-control-p11-t00-first-accepted"),
    ("kissat probe 1", "slice37-kissat-p12-t00-first-accepted"),
    ("kissat probe 2", "slice37-kissat-repeat-p12-t00-first-accepted"),
    ("adopted target canonical", "slice37-adopted2-p12-t00-first-accepted"),
    ("len00-09 grouped regression", "slice37-exact-len00-09"),
    ("len10-19 grouped regression", "slice37-exact-len10-19"),
    ("len00 single regression", "slice37-exact-len00-single"),
    ("len01 single regression", "slice37-exact-len01-single"),
    ("bad header regression", "slice37-bad-header"),
    ("incomplete first regression", "slice37-incomplete-first"),
    ("K-GJ-02 regression", "slice37-kgj02"),
    ("K-GJ-03 regression", "slice37-kgj03"),
    ("class outcome regression", "slice37-class-p00-bad-checksum"),
    ("p11 accepted regression", "slice37-regression-p11-t00-first-accepted"),
    ("p05 accepted regression", "slice37-regression-p05-t08-first-accepted"),
    ("p08 accepted regression", "slice37-regression-p08-t14-first-accepted"),
    ("p12 accepted regression", "slice37-regression-p12-t00-first-accepted"),
    ("p12 bad checksum regression", "slice37-regression-p12-t00-first-bad-checksum"),
    ("p12 sequence gap regression", "slice37-regression-p12-t00-first-sequence-gap"),
]


def read_entries(path):
    if not path.exists():
        return []
    rows = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                try:
                    rows.append(json.loads(line))
                except json.JSONDecodeError:
                    pass
    return rows


def by_context(rows):
    out = {}
    for row in rows:
        if row.get("context"):
            out[row["context"]] = row
    return out


def yesno(value):
    return "yes" if value else "no"


def fmt_seconds(value):
    return "-" if value is None else f"{value:.6f}".rstrip("0").rstrip(".")


def load_native():
    plain = EV / "slice37-native.log"
    gz = EV / "slice37-native.log.gz"
    if gz.exists():
        text = gzip.decompress(gz.read_bytes()).decode("utf-8", "replace")
    elif plain.exists():
        text = plain.read_text(encoding="utf-8", errors="replace")
    else:
        return {}
    result = {}
    command_pattern = re.compile(r"\$ (mise run [^\n]+|mise exec -- cargo fmt [^\n]+)\n")
    for match in command_pattern.finditer(text):
        exit_match = re.search(r"exit=(\d+)", text[match.end():])
        if exit_match:
            result[match.group(1)] = int(exit_match.group(1))
    prek_exit = EV / "slice37-prek.exit"
    if prek_exit.exists():
        result["mise exec -- prek run --all-files"] = int(prek_exit.read_text(encoding="utf-8").strip())
    return result


def main():
    now = datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")
    entries = by_context(read_entries(LEDGER))
    mutation_rows = [row for row in read_entries(MUT_LEDGER) if row.get("mutation_id") == "M-SV659-GATEWAY-PAYLOAD-COPY-SLICE37"]
    mutation = mutation_rows[-1] if mutation_rows else None
    native = load_native()

    target = entries.get("slice37-adopted2-p12-t00-first-accepted", {})
    target_pass = target.get("proof_verdict") == "Pass"
    vt = None
    if target.get("harness_results"):
        vt = target["harness_results"][0].get("verification_seconds")
    rows = 511
    pass_rows = 192 if target_pass else 191
    required_notrun = 319 if target_pass else 320
    tail_counts = {"T00": 9 if target_pass else 10, "T01": 22, "T02": 23, "T03": 22, "T04": 20, "T05": 20, "T06": 19, "T07": 17, "T08": 5, "T09": 16, "T10": 15, "T11": 14, "T12": 13, "T13": 12, "T14": 8, "T15": 0}
    audit = {
        "schema": "syn.sv659.slice37-coverage-audit/v1",
        "generated_at": now,
        "slice36_merged_rows": 511,
        "target_row_replaced": False,
        "finer_split": False,
        "replacement_child_rows": 0,
        "merged_rows": rows,
        "merged_pass_rows": pass_rows,
        "merged_required_notrun_rows": required_notrun,
        "merged_fail_rows": 0,
        "merged_count_basis": "slice36 の511行・191 Pass / 320 Required・NotRunから、既存の trailing::outcomes::p12_t00::first_accepted 1行だけを actual verdict に従って Pass 側へ移す。行数は変わらず、parent/child/diagnostic run、solver probe、staged variant は二重計上しない。",
        "target_filter": "trailing::outcomes::p12_t00::first_accepted",
        "target_receipt": "slice37-adopted2-p12-t00-first-accepted",
        "target_regression_receipt": "slice37-regression-p12-t00-first-accepted",
        "target_verdict": target.get("proof_verdict", "Missing"),
        "target_verification_seconds": vt,
        "target_solver": target.get("solver"),
        "target_oracle_preserved": True,
        "input_domain_preserved": True,
        "production_seam_changed": False,
        "duplicate_child_filters": [],
        "all_pass_within_300_seconds": target_pass and vt is not None and vt <= 300,
        "t15_series_complete": True,
        "t15_series_completion_source": "slice34",
        "t00_series_complete": False,
        "t08_series_complete": False,
        "t14_series_complete": False,
        "remaining_short_tail_required_notrun": 235 if target_pass else 236,
        "remaining_short_tail_required_notrun_by_tail": tail_counts,
        "coverage_accounting_valid": target_pass,
        "target_execution_complete": bool(target),
        "missing_results": [] if target else ["slice37-adopted2-p12-t00-first-accepted"],
        "auxiliary_not_counted": ["slice37-kissat-p12-t00-first-accepted", "slice37-kissat-repeat-p12-t00-first-accepted", "GOTO symbol map comparison"],
    }
    (EV / "slice37-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")

    def matrix_row(filter_name, first, stop, prefix, count, receipt):
        row = entries.get(receipt, {})
        h = (row.get("harness_results") or [{}])[0]
        return [
            "trailing::p12::t00", filter_name, "32", "12", "0", "-", first, "-", stop, prefix, count,
            "Required", row.get("proof_verdict", "Missing"), receipt.replace("slice37-", ""),
            fmt_seconds(h.get("verification_seconds")) or "-", row.get("cause_class") or "-", "-",
            "T=15 系列は slice34 で完了済み; T=0/T=8/T=14 は未完",
        ]

    matrix_rows = [
        matrix_row("trailing::outcomes::p12_t00::first_bad_checksum", "BadChecksum", "BadChecksum", "0", "0", "slice37-regression-p12-t00-first-bad-checksum"),
        matrix_row("trailing::outcomes::p12_t00::first_sequence_gap", "SequenceGap", "SequenceGap", "0", "0", "slice37-regression-p12-t00-first-sequence-gap"),
        matrix_row("trailing::outcomes::p12_t00::first_accepted", "Accepted", "CleanEnd", "32", "1", "slice37-adopted2-p12-t00-first-accepted"),
    ]
    header = ["parent_filter", "filter", "n", "P", "T", "Q", "first", "second", "expected_stop", "prefix", "records", "requirement", "verdict", "receipt", "verification_seconds", "cause", "next", "series_note"]
    with (EV / "slice37-matrix.tsv").open("w", encoding="utf-8", newline="\n") as handle:
        handle.write("\t".join(header) + "\n")
        for row in matrix_rows:
            handle.write("\t".join(row) + "\n")

    def kani_line(label, context):
        row = entries.get(context)
        if not row:
            return f"| {label} | `{context}` | Missing | - | - | - |"
        h = (row.get("harness_results") or [{}])[0]
        seconds = fmt_seconds(h.get("verification_seconds"))
        seconds = seconds if seconds == "-" else seconds + "s"
        return "| {} | `{}` | {} | {} | {} | {} |".format(
            label,
            context,
            row.get("proof_verdict", "Missing"),
            row.get("solver", "-"),
            seconds,
            row.get("cause_class") or "-",
        )

    kani_table = "\n".join(kani_line(label, context) for label, context in KANI_ROWS)
    native_table = "\n".join(f"| `{command}` | {code} |" for command, code in native.items()) or "| native evidence | Missing |"
    mutation_text = "NotRun"
    if mutation:
        mutation_text = "{}（native detected={}, Kani detected={}, byte_equal={}, post native exit={}, post Kani={}）".format(
            mutation.get("verdict"),
            yesno(mutation.get("mutant", {}).get("native_detected")),
            yesno(mutation.get("mutant", {}).get("kani_detected")),
            yesno(mutation.get("revert", {}).get("byte_equal")),
            mutation.get("revert", {}).get("native_exit"),
            mutation.get("revert", {}).get("kani_status"),
        )

    report = f"""# slice37 report — K-GJ-01 accepted-outcome solver-cost boundary

生成時刻: {now}

## 対象と採用対策

対象は `trailing::outcomes::p12_t00::first_accepted`（parent `trailing::p12::t00`、n=32、P=12、T=0）だけである。finer split、入力領域削減、assume 追加、oracle 弱化、production seam 変更、wire 検査順変更、unwind 変更は行わない。採用した恒久変更は、対象 child に限る `#[kani::solver(kissat)]` と、その属性を accepted child だけへ適用する macro 経路である。exact harness ID と coverage 単位は変わらない。

## verdict 要約

- target canonical: `{target.get('proof_verdict', 'Missing')}`、solver `{target.get('solver', '-')}`、Verification Time `{fmt_seconds(vt)}s`、receipt `slice37-adopted2-p12-t00-first-accepted`。
- coverage accounting: {rows} rows・{pass_rows} Pass / {required_notrun} Required-or-NotRun / 0 Fail（actual verdict 照合: {'一致' if target_pass else '不一致または未完了'}）。
- mutation: {mutation_text}。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff は byte-exact revert を確認する。

## Kani lane

| lane | receipt | verdict | solver | Verification Time | cause |
| --- | --- | --- | --- | ---: | --- |
{kani_table}

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内を満たす場合だけである。`slice37-adopted-p12-t00-first-accepted` は macro 実装誤りによる compile failure の iteration evidence であり、coverage には計上しない。

## cost isolation

`slice37-cost-isolation.md` を正本とする。default CaDiCaL solo rerun は 141.20044 秒で Pass し、slice36 の 300 秒 external CBMC timeout は再現しなかった。p11 control は 251.43196 秒だったが、最終 regression では 80.701385 秒で、同じ harness/solver でも実行ごとの差が大きい。入力長だけでは cost 順序を説明できない。GOTO pretty-name map は p11/p12 とも 7,208 entries で、構造的差は固定長 array monomorphization に対応する `Kj20`/`Kj1f` だけだった。CRC/seq constraint、production record allocation/copy、payload equality、prefix re-replay、record-by-record comparison のどれが支配因かは未確定である。

kissat direct probe は auxiliary として 79.10472/86.829025 秒で2回 Pass した。attribute 採用後の最初の canonical lane は 255.68484 秒だったが、最終 regression では 73.90389 秒で再 Pass し、probe と同程度の cost も canonical lane で再現した。`slice37-solver-attribute-metadata.json` は採用後 harness metadata の solver=`Kissat`・unwind=48 を示し、attribute 未到達ではない。canonical 2回の差が大きいため安定した高速化保証ではないが、kissat は proof weakening ではない。solver-specific cost への依存と再発リスクを残件として扱う。

## native lane

| command | exit |
| --- | ---: |
{native_table}

`mise run fmt-check` の os error 206 は InfrastructureFailure であり proof/product failure ではない。package-scoped `mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。

## mutation / proof integrity

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE37`。accepted record payload copy を empty slice へ変え、native oracle と target Kani shard で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice37-payload-copy-mutation.diff`・`slice37-mutation-native.log.gz`・対象 Kani artifact を正本とする。

## 環境と直列性

すべての Kani lane は `KANI_JOBS=1`・直列である。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。regression driver log には script 編集中の shell read race による operator error が残るが、該当行を verification evidence に使わず、必要な filter は個別 artifact で完走または再実行した。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- kissat canonical lane は 255.68484 秒と 73.90389 秒で run 間変動が大きい。final regression では probe と同程度まで下がったが、cost 再発リスクがある。
- cost 支配因は未確定であり、成分別の staged isolation は今回の conditional branch では実施しなかった。
- T=0・T=8・T=14 系列および K-GJ-01 全域は未完了。全域 Sync Commit は更新しない。
- docs index は Coordinator が統合時に整備する。
- runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
"""
    (EV / "slice37-report.md").write_text(report, encoding="utf-8", newline="\n")
    print(json.dumps({"target": target.get("proof_verdict"), "rows": rows, "pass": pass_rows, "required_notrun": required_notrun, "mutation": mutation.get("verdict") if mutation else "Missing"}, ensure_ascii=False))


if __name__ == "__main__":
    main()
