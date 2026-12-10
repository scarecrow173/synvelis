"""Append slice48 sections to the three Issue #659 docs from final coverage data."""

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
audit = json.loads((EV / "slice48-coverage-audit.json").read_text(encoding="utf-8"))
rows = audit["merged_rows"]
pass_rows = audit["merged_pass_rows"]
required = audit["merged_required_notrun_rows"]
fail = audit["merged_fail_rows"]
child_pass = audit["child_pass_count"]
child_fail = audit["child_fail_count"]
child_notrun = audit["child_notrun_count"]
short_tail = audit["remaining_short_tail_required_notrun"]
tails = audit["remaining_short_tail_required_notrun_by_tail"]
tail_text = "、".join(f"{k}={v}" for k, v in tails.items())
verdict_text = f"{child_pass} Pass / {child_fail} Fail / {child_notrun} NotRun-or-Missing"
series_note = "T=8 系列（P00〜P16）は本 slice で完結" if audit.get("t08_series_complete") else "T=8 系列は未完のまま"

spec = f"""
## synvelis#659 slice 48 K-GJ-01 short-tail T=8 系列完結

slice 20 の short-tail outcome 分割を `trailing::p01::t08`、`trailing::p00::t08` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ29、28である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p00_t08` を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は slice47 merged coverage の529行・219 Pass / 310 Required・NotRun / 0 Fail を直接使う。実走 verdict は {verdict_text} で、merge accounting は{rows}行・{pass_rows} Pass / {required} Required・NotRun / {fail} Fail である。{series_note}だが、T=0、T=14 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice48 evidence](../../evidence/sv659/slice48-report.md) に記録する。
"""

design = f"""
## slice 48 K-GJ-01 short-tail T=8 系列の完結

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 48 では、この helper を変更せず、slice 47 後も coverage 上 Required / NotRun のままだった T=8 系列の残り2 parent `trailing::p01::t08`（n=29）、`trailing::p00::t08`（n=28）へ適用する。T=8 系列（P00〜P16）は P02〜P16 が分解済みであり、両 parent が Pass 側へ移れば系列完了となる。選定規則の「T=8 下側 residual を降順で閉じる」に従い P01→P00 の順である。2件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 2件の追加に閉じる。accepted expectation は `P01/T08` が `TornTail`・prefix=21・records=1、`P00/T08` が `TornTail`・prefix=20・records=1 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は両件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice48 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline の529行から親2行を外した527行へ子6行を加えた533行である。実走 verdict は {verdict_text} で、merge accounting は{rows}行・{pass_rows} Pass / {required} Required・NotRun / {fail} Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice48 evidence](../../evidence/sv659/slice48-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48 で完結済みである。{series_note}。T=0、T=14 など他系列には残余 parent があるため、slice48 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は{short_tail}件で、T別内訳は {tail_text} である。
"""

testspec = f"""
## slice 48 K-GJ-01 short-tail T=8 系列の完結

| ID | 検証 |
| --- | --- |
| SV659-S48-D1 | 対象 parent が slice 47 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice48-target-audit.json) で確認する。選定が T=8 系列の残り2 parent（P01→P00 降順）を含み、2件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S48-K1 | [置換 matrix](../../evidence/sv659/slice48-matrix.tsv) の親2件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 529件・219 Pass / 310 Required or NotRun / 0 Fail から actual verdict に従って{rows}件・{pass_rows} Pass / {required} Required or NotRun / {fail} Fail になることを [coverage audit](../../evidence/sv659/slice48-coverage-audit.json) で確認する。slice47 baseline を直接使い、新たな historical artifact correction を引き継がないことを target audit、coverage audit、report で確認する |
| SV659-S48-K2 | 正規 Kani 入口で `trailing::outcomes::p01_t08`、`trailing::outcomes::p00_t08` 配下の6 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S48-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表、slice47 代表（p15_t00 first_bad_checksum）を含む34 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S48-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S48-L1 | [lane ledger](../../evidence/sv659/slice48-lane-ledger.md) と [lane audit](../../evidence/sv659/slice48-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、親行と diagnostic run、solo rerun、control、solver probe、mutation run を二重計上しない。全域が完走するまで全域 Sync Commit は更新しない。
"""

for rel, addition in [
    ("docs/specs/formal-verification.md", spec),
    ("docs/designs/issue-659-verification-redesign.md", design),
    ("docs/test-specs/issue-659-verification-redesign.md", testspec),
]:
    path = ROOT / rel
    text = path.read_text(encoding="utf-8")
    if "slice 48" in text or "SV659-S48-" in text:
        raise SystemExit(f"slice48 section already exists: {rel}")
    if not text.endswith("\n"):
        text += "\n"
    path.write_text(text + addition, encoding="utf-8", newline="\n")
    print(f"updated {rel}")
