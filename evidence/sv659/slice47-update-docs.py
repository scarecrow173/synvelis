"""Append slice47 sections to the three Issue #659 docs from final coverage data."""

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
audit = json.loads((EV / "slice47-coverage-audit.json").read_text(encoding="utf-8"))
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

spec = f"""
## synvelis#659 slice 47 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p15::t00`、`trailing::p02::t08`、`trailing::p05::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ35、30、39である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p02_t08`、`trailing::outcomes::p05_t14` を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は slice39 merged coverage の523行・210 Pass / 313 Required・NotRun / 0 Fail を直接使う。slice40〜46 は authorization/recovery 系で trailing replay matrix を変更していない。実走 verdict は {verdict_text} で、merge accounting は{rows}行・{pass_rows} Pass / {required} Required・NotRun / {fail} Fail である。T=15 系列（P00〜P09）は slice34 で完結済みだが、T=0、T=8、T=14 は残余 parent があるため完了宣言しない。K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice47 evidence](../../evidence/sv659/slice47-report.md) に記録する。
"""

design = f"""
## slice 47 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 47 では、この helper を変更せず、slice 39 後も coverage 上 Required / NotRun のままだった `trailing::p15::t00`（n=35）、`trailing::p02::t08`（n=30）、`trailing::p05::t14`（n=39）へ適用する。`P15/T00` は `T=0` 下端で既分解の `P14/T00` に続く昇順候補、`P02/T08` は `T=8` の下側 residual を降順に閉じる候補、`P05/T14` は `T=14` 上限境界で既分解の `P06/T14` に続く降順候補である。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 3件の追加に閉じる。accepted expectation は `P15/T00` が `CleanEnd`・prefix=35・records=1、`P02/T08` が `TornTail`・prefix=22・records=1、`P05/T14` が `TornTail`・prefix=25・records=1 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は `P15/T00` が high、`P02/T08` と `P05/T14` が medium とする。cost spike だけを理由に parent 数を減らさず、slice47 では kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline の523行から親3行を外した520行へ子9行を加えた529行である。実走 verdict は {verdict_text} で、merge accounting は{rows}行・{pass_rows} Pass / {required} Required・NotRun / {fail} Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice47 evidence](../../evidence/sv659/slice47-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34 で完結済みであり、slice47 で新たに完了させる系列ではない。`trailing::p15::t00` が Pass 側へ移っても T=0 には残余 parent があり、`trailing::p02::t08` が Pass 側へ移っても T=8 には残余 parent があり、`trailing::p05::t14` が Pass 側へ移っても T=14 には残余 parent があるため、slice47 ではどの系列も完了宣言しない。actual verdict 時点の short-tail Required/NotRun は{short_tail}件で、T別内訳は {tail_text} である。
"""

testspec = f"""
## slice 47 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S47-D1 | 対象 parent が slice 39 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice47-target-audit.json) で確認する。選定が `T=0` 昇順の次、`T=8` 下側 residual の降順次、`T=14` 上限境界からの降順次を含み、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S47-K1 | [置換 matrix](../../evidence/sv659/slice47-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 523件・210 Pass / 313 Required or NotRun / 0 Fail から actual verdict に従って{rows}件・{pass_rows} Pass / {required} Required or NotRun / {fail} Fail になることを [coverage audit](../../evidence/sv659/slice47-coverage-audit.json) で確認する。slice39 baseline を直接使い、新たな historical artifact correction を引き継がないことを target audit、coverage audit、report で確認する |
| SV659-S47-K2 | 正規 Kani 入口で `trailing::outcomes::p15_t00`、`trailing::outcomes::p02_t08`、`trailing::outcomes::p05_t14` 配下の9 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S47-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表を含む33 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S47-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S47-L1 | [lane ledger](../../evidence/sv659/slice47-lane-ledger.md) と [lane audit](../../evidence/sv659/slice47-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、親行と diagnostic run、solo rerun、control、solver probe、mutation run を二重計上しない。全域が完走するまで全域 Sync Commit は更新しない。
"""

for rel, addition in [
    ("docs/specs/formal-verification.md", spec),
    ("docs/designs/issue-659-verification-redesign.md", design),
    ("docs/test-specs/issue-659-verification-redesign.md", testspec),
]:
    path = ROOT / rel
    text = path.read_text(encoding="utf-8")
    if "slice 47" in text or "SV659-S47-" in text:
        raise SystemExit(f"slice47 section already exists: {rel}")
    if not text.endswith("\n"):
        text += "\n"
    path.write_text(text + addition, encoding="utf-8", newline="\n")
    print(f"updated {rel}")
