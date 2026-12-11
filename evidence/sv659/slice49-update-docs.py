"""Append slice49 sections to the three Issue #659 docs from final coverage data."""

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
audit = json.loads((EV / "slice49-coverage-audit.json").read_text(encoding="utf-8"))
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
series_note = "T=14 系列（P00〜P10）は本 slice で完結" if audit.get("t14_series_complete") else "T=14 系列は未完のまま"

spec = f"""
## synvelis#659 slice 49 K-GJ-01 short-tail T=14 系列完結

slice 20 の short-tail outcome 分割を `trailing::p04::t14`、`trailing::p03::t14`、`trailing::p02::t14`、`trailing::p01::t14`、`trailing::p00::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ38、37、36、35、34である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice48 merged、PR #979 取込済み）の533行・225 Pass / 308 Required・NotRun / 0 Fail を直接使う。slice49 の対象選定・freeze は pre-#979 base の slice47 coverage（529行・219 Pass / 310 Required・NotRun / 0 Fail）で実施し、旧 merge accounting 539行・234 Pass / 305 Required・NotRun / 0 Fail は pre-#979 基準の値である。実走 verdict は {verdict_text} で、merge accounting は{rows}行・{pass_rows} Pass / {required} Required・NotRun / {fail} Fail である。{series_note}だが、T=0、T=1〜T=13 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice49 evidence](../../evidence/sv659/slice49-report.md) に記録する。
"""

design = f"""
## slice 49 K-GJ-01 short-tail T=14 系列の完結

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 49 では、この helper を変更せず、slice 47 後も coverage 上 Required / NotRun のままだった T=14 系列の残り5 parent `trailing::p04::t14`（n=38）、`trailing::p03::t14`（n=37）、`trailing::p02::t14`（n=36）、`trailing::p01::t14`（n=35）、`trailing::p00::t14`（n=34）へ適用する。T=14 系列（P00〜P10）は P05〜P10 が分解済みであり、5件すべてが Pass 側へ移れば系列完了となる。選定規則の「T=14 上限境界からの降順残りを閉じる」に従い P04→P00 の順である。5件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 5件の追加に閉じる。accepted expectation は `P04/T14` が `TornTail`・prefix=24・records=1、`P03/T14` が prefix=23、`P02/T14` が prefix=22、`P01/T14` が prefix=21、`P00/T14` が prefix=20 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は5件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice49 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、merge 後の baseline 533行（slice48 merged coverage）から親5行を外した528行へ子15行を加えた543行である。実走 verdict は {verdict_text} で、merge accounting は{rows}行・{pass_rows} Pass / {required} Required・NotRun / {fail} Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice49 evidence](../../evidence/sv659/slice49-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）で完結済みである。{series_note}。T=0、T=1〜T=13 など他系列には残余 parent があるため、slice49 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は{short_tail}件で、T別内訳は {tail_text} である。
"""

testspec = f"""
## slice 49 K-GJ-01 short-tail T=14 系列の完結

| ID | 検証 |
| --- | --- |
| SV659-S49-D1 | 対象 parent が slice 47 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice49-target-audit.json) で確認する。選定が T=14 系列の残り5 parent（P04→P00 降順）を含み、5件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S49-K1 | [置換 matrix](../../evidence/sv659/slice49-matrix.tsv) の親5件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 533件・225 Pass / 308 Required or NotRun / 0 Fail（slice48 merged coverage）から actual verdict に従って{rows}件・{pass_rows} Pass / {required} Required or NotRun / {fail} Fail になることを [coverage audit](../../evidence/sv659/slice49-coverage-audit.json) で確認する。slice48（PR #979）merge 後の main coverage を baseline に使い、旧 539件・234 Pass / 305 Required or NotRun / 0 Fail が pre-#979 基準の値であることを target audit、coverage audit、report で確認する |
| SV659-S49-K2 | 正規 Kani 入口で `trailing::outcomes::p04_t14`、`trailing::outcomes::p03_t14`、`trailing::outcomes::p02_t14`、`trailing::outcomes::p01_t14`、`trailing::outcomes::p00_t14` 配下の15 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S49-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表、slice47 代表（p15_t00 first_bad_checksum）を含む34 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S49-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S49-L1 | [lane ledger](../../evidence/sv659/slice49-lane-ledger.md) と [lane audit](../../evidence/sv659/slice49-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、親行と diagnostic run、solo rerun、control、solver probe、mutation run を二重計上しない。全域が完走するまで全域 Sync Commit は更新しない。
"""

SECTIONS = [
    ("docs/specs/formal-verification.md", "## synvelis#659 slice 49", spec),
    ("docs/designs/issue-659-verification-redesign.md", "## slice 49 K-GJ-01", design),
    ("docs/test-specs/issue-659-verification-redesign.md", "## slice 49 K-GJ-01", testspec),
]
for rel, header, addition in SECTIONS:
    path = ROOT / rel
    text = path.read_text(encoding="utf-8")
    idx = text.rfind("\n" + header)
    if idx == -1 and text.startswith(header):
        idx = 0
    if idx != -1:
        text = text[:idx] + "\n"
    if not text.endswith("\n"):
        text += "\n"
    path.write_text(text + addition, encoding="utf-8", newline="\n")
    print(f"updated {rel}")
