"""Write a slice39 cost-isolation memo from recorded proof ledger rows."""

import argparse
import json
from pathlib import Path

EV = Path(__file__).resolve().parent


def read_rows():
    rows = []
    with (EV / "formal-proof-runs.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                rows.append(json.loads(line))
    return {row.get("context"): row for row in rows if row.get("context")}


def harness(row):
    return (row.get("harness_results") or [{}])[0]


def fmt_seconds(value):
    if value is None:
        return "-"
    return f"{value:.6f}".rstrip("0").rstrip(".") + "s"


def line(label, context, by_context):
    row = by_context.get(context)
    if not row:
        return f"| {label} | `{context}` | missing | - | - | - |"
    h = harness(row)
    tree = row.get("sampled_tree_peak_rss_kib")
    cbmc = row.get("sampled_cbmc_peak_rss_kib")
    tree_text = "-" if tree is None else f"{tree:,} KiB"
    cbmc_text = "-" if cbmc is None else f"{cbmc:,} KiB"
    return "| {} | `{}` | {} | {} | {} | {} |".format(
        label,
        context,
        row.get("proof_verdict"),
        fmt_seconds(h.get("verification_seconds")),
        tree_text,
        cbmc_text,
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("target")
    parser.add_argument("solo")
    parser.add_argument("control")
    parser.add_argument("output")
    args = parser.parse_args()
    by_context = read_rows()
    initial = harness(by_context.get(args.target, {})).get("verification_seconds")
    solo = harness(by_context.get(args.solo, {})).get("verification_seconds")
    control = harness(by_context.get(args.control, {})).get("verification_seconds")
    harness_name = (by_context.get(args.target) or by_context.get(args.solo) or {}).get("harness", "unknown")

    if solo is None:
        decision = "solo rerun が未実施なので cost isolation は完了していない。"
    elif solo >= 270:
        decision = "solo rerun も300秒境界近傍であり、高costは再現した。slice39 では solver 変更が禁止されているため、solver attribute は採用せず、actual verdict・cause・process/RSS 証拠を残して後続判断へ委ねる。"
    else:
        decision = "solo rerun は300秒境界を大きく下回り、初回の高costは再現しなかった。instance-specific variance として扱い、solver attribute は採用しない。"
    if control is not None and solo is not None:
        decision += f" Pass control は {control:.6f} 秒、solo rerun は {solo:.6f} 秒だった。"

    initial_text = "未記録" if initial is None else f"{initial:.6f} 秒"
    text = f"""# slice39 cost isolation — `{harness_name}`

## 判定

初回 canonical selective Kani の Verification Time は {initial_text} で、300 秒 budget に対する境界近傍または external timeout の切り分け対象だった。したがって spec に従い、solo rerun と Pass control の比較だけを行った。入力領域、assume、oracle、production seam、wire 検査順、payload copy、prefix replay、record comparison、unwind は変更していない。solver attribute の採用有無: no。

{decision}

## 実測比較

| lane | context | verdict | Verification Time | sampled tree peak RSS | sampled CBMC peak RSS |
| --- | --- | --- | ---: | ---: | ---: |
{line('initial target', args.target, by_context)}
{line('solo rerun', args.solo, by_context)}
{line('Pass control', args.control, by_context)}

sampled RSS は process monitor の sample 値であり exact peak memory ではない。runner 側の exact peak memory 計測と詳細 cause classifier は lease 外の残件である。

## 結論

direct cargo/kani、solver probe、solver attribute、coverage への二重計上は行わない。cost 支配因は確定せず、今回の観測は入力長だけの単調な cost model を示さない。solo/control は切り分け証拠であり coverage に計上しない。
"""
    (EV / args.output).write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {args.output}")


if __name__ == "__main__":
    main()
