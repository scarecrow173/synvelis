"""Compute remaining K-GJ-01 parent partitions for slice47 selection."""

import re
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TRAILING = ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing.rs"
OUTCOMES = ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"


def main():
    text = TRAILING.read_text(encoding="utf-8")
    parents = {}
    for m in re.finditer(r"mod p(\d+) \{(.*?)\n\}", text, re.S):
        p = int(m.group(1))
        body = m.group(2)
        fm = re.search(r"fixed_lengths! \{\d+;(.*?)\}", body, re.S)
        if fm:
            for t in re.findall(r"t(\d+):", fm.group(1)):
                parents[(p, int(t))] = "short_or_partial"
        for sm in re.finditer(r"second_frame! \{\d+, \d+, t(\d+);(.*?)\}", body, re.S):
            t = int(sm.group(1))
            qs = [int(x) for x in re.findall(r"q(\d+):", sm.group(2))]
            parents[(p, t)] = ("second_frame", qs)

    out = OUTCOMES.read_text(encoding="utf-8")
    decomp = set()
    for m in re.finditer(r"short_tail_outcomes!\((\w+), (\d+), (\d+)", out):
        decomp.add(("short", int(m.group(2)), int(m.group(3))))
    for m in re.finditer(r"header_without_crc_outcomes!\((\w+), (\d+), (\d+)", out):
        decomp.add(("hwcrc", int(m.group(2)), int(m.group(3))))
    for m in re.finditer(r"second_complete_outcomes!\((\w+), (\d+), (\d+), (\d+)", out):
        decomp.add(("second", int(m.group(2)), int(m.group(3)), int(m.group(4))))

    short_parents = sorted(
        (p, t) for (p, t), k in parents.items() if k == "short_or_partial" and t < 16
    )
    hwcrc_parents = sorted(
        (p, t) for (p, t), k in parents.items() if k == "short_or_partial" and 16 <= t <= 19
    )
    second_rows = []
    for (p, t), k in sorted(parents.items()):
        if isinstance(k, tuple):
            for q in k[1]:
                second_rows.append((p, t, q))

    rem_short = [(p, t) for p, t in short_parents if ("short", p, t) not in decomp]
    rem_hwcrc = [(p, t) for p, t in hwcrc_parents if ("hwcrc", p, t) not in decomp]
    rem_second = [
        (p, t, q) for p, t, q in second_rows if ("second", p, t, q) not in decomp
    ]

    print(f"short-tail parents total={len(short_parents)} decomposed={len(short_parents)-len(rem_short)} remaining={len(rem_short)}")
    print("remaining short by T:", dict(sorted(Counter(t for _, t in rem_short).items())))
    print("remaining short by P,T:")
    for p, t in rem_short:
        print(f"  p{p:02d}_t{t:02d}")
    print(f"hwcrc parents total={len(hwcrc_parents)} remaining={len(rem_hwcrc)}: {rem_hwcrc}")
    print(f"second_complete rows total={len(second_rows)} remaining={len(rem_second)}")
    for row in rem_second:
        print(f"  p{row[0]:02d}_t{row[1]:02d}_q{row[2]:02d}")


if __name__ == "__main__":
    main()
