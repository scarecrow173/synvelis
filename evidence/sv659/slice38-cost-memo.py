"""Write the slice38 cost-isolation memo from recorded proof ledger rows."""
import json
from pathlib import Path

EV = Path(__file__).resolve().parent
rows = []
with (EV / "formal-proof-runs.jsonl").open(encoding="utf-8") as handle:
    for line in handle:
        if line.strip():
            rows.append(json.loads(line))
by_context = {row.get("context"): row for row in rows if row.get("context")}

TARGET = "slice38-p13-t00-first-accepted"
SOLO = "slice38-cost-solo-p13-t00-first-accepted"
CONTROL = "slice38-regression-p11-t00-first-accepted"

def harness(row):
    return (row.get("harness_results") or [{}])[0]

def line(label, context):
    row = by_context.get(context)
    if not row:
        return f"| {label} | `{context}` | missing | - | - | - |"
    h = harness(row)
    vt = h.get("verification_seconds")
    vt_text = "-" if vt is None else f"{vt:.6f}".rstrip("0").rstrip(".") + "s"
    tree = row.get("sampled_tree_peak_rss_kib")
    cbmc = row.get("sampled_cbmc_peak_rss_kib")
    tree_text = "-" if tree is None else f"{tree:,} KiB"
    cbmc_text = "-" if cbmc is None else f"{cbmc:,} KiB"
    return "| {} | `{}` | {} | {} | {} | {} |".format(label, context, row.get("proof_verdict"), vt_text, tree_text, cbmc_text)

initial = harness(by_context.get(TARGET, {})).get("verification_seconds")
solo = harness(by_context.get(SOLO, {})).get("verification_seconds")
control = harness(by_context.get(CONTROL, {})).get("verification_seconds")
solver_adopted = False

if solo is None:
    decision = "solo rerun が未実施なので cost isolation は完了していない。"
elif solo >= 270:
    decision = "solo rerun も300秒境界近傍であり、高costは再現した。ただし初回・solo rerun とも timeout ではなく default CaDiCaL の canonical Pass が成立している。timeout 失敗を解消する必要性がない段階で solver-specific な kissat attribute を付けることは予防的 solver 変更にあたるため採用せず、再発リスクを残件として記録する。"
else:
    decision = "solo rerun は300秒境界を大きく下回り、初回の高costは再現しなかった。instance-specific variance として扱い、solver attribute は採用しない。"
if control is not None and solo is not None:
    decision += f" Pass control `p11_t00::first_accepted` は {control:.6f} 秒、solo rerun は {solo:.6f} 秒だった。"

text = f"""# slice38 cost isolation — `trailing::outcomes::p13_t00::first_accepted`

## 判定

初回 canonical selective Kani の Verification Time は {initial:.6f} 秒で、300 秒 budget 内だが境界近傍だった。したがって spec に従い、solo rerun と Pass control の比較だけを行った。入力領域、assume、oracle、production seam、wire 検査順、payload copy、prefix replay、record comparison、unwind は変更していない。solver attribute の採用有無: {'yes' if solver_adopted else 'no'}。

{decision}

## 実測比較

| lane | context | verdict | Verification Time | sampled tree peak RSS | sampled CBMC peak RSS |
| --- | --- | --- | ---: | ---: | ---: |
{line('initial target', TARGET)}
{line('solo rerun', SOLO)}
{line('Pass control p11_t00', CONTROL)}

sampled RSS は process monitor の sample 値であり exact peak memory ではない。runner 側の exact peak memory 計測と詳細 cause classifier は lease 外の残件である。

## 結論

default CaDiCaL の canonical selective Kani は Pass した。direct cargo/kani、solver probe、solver attribute、coverage への二重計上は行わない。cost 支配因は確定せず、今回の観測は入力長だけの単調な cost model を示さない。`p13_t00` accepted は 300 秒境界に近い初回観測があったため、次 slice でも再発リスクとして扱う。
"""
(EV / "slice38-cost-isolation.md").write_text(text, encoding="utf-8", newline="\n")
print("wrote slice38-cost-isolation.md")
