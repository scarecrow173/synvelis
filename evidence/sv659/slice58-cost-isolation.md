# slice58 cost isolation — `trailing::outcomes::p04_t06::first_accepted`

## 判定

初回 canonical selective Kani の Verification Time は 283.3999 秒で、300 秒 budget 内だが境界近傍だった。実行時刻は audio-lens リポジトリの al-media Kani lane（cbmc 1 stream）が WSL 内で併走していた時間帯と重なっており、同時間帯の重い regression leg 3件（`slice58-slice51-representative`、`slice58-slice52-representative`、`slice58-slice55-representative`）は external CBMC timeout で NotRun となり solo rerun で Pass している。したがって spec に従い、solo rerun と Pass control の比較だけを行った。入力領域、assume、oracle、production seam、wire 検査順、payload copy、prefix replay、record comparison、unwind は変更していない。solver attribute の採用有無: no。

solo rerun は 300 秒境界を大きく下回り、初回の高 cost は再現しなかった。instance-specific variance（併走 lane による CPU 競合を含む）として扱い、solver attribute は採用しない。

## 実測比較

| lane | context | verdict | Verification Time | sampled tree peak RSS | sampled CBMC peak RSS |
| --- | --- | --- | ---: | ---: | ---: |
| initial target | `slice58-p04-t06-first-accepted` | Pass | 283.3999s | 3,773,516 KiB | 1,906,628 KiB |
| solo rerun | `slice58-cost-solo-p04-t06-first-accepted` | Pass | 77.60385s | 3,124,728 KiB | 1,902,260 KiB |
| Pass control p17_t06 | `slice58-p17-t06-first-accepted` | Pass | 90.809654s | 4,804,824 KiB | 2,480,280 KiB |
| Pass control p18_t06 | `slice58-p18-t06-first-accepted` | Pass | 92.244125s | 4,473,080 KiB | 2,506,648 KiB |
| Pass control p17_t07 (slice57 rep) | `slice58-slice57-representative` | Pass | 229.47899s | 5,271,692 KiB | 2,525,448 KiB |
| Pass control p11_t00 | `slice58-regression-p11-t00-first-accepted` | Pass | 138.60545s | 3,893,752 KiB | 2,050,388 KiB |

sampled RSS は process monitor の sample 値であり exact peak memory ではない。runner 側の exact peak memory 計測と詳細 cause classifier は lease 外の残件である。

## 結論

default CaDiCaL の canonical selective Kani は Pass した。direct cargo/kani、solver probe、solver attribute、coverage への二重計上は行わない。cost 支配因は確定せず、今回の観測は入力長だけの単調な cost model を示さない。`p04_t06` accepted は 300 秒境界に近い初回観測があったため、次 slice でも再発リスクとして扱う。併走 lane との干渉で external timeout となった regression 3件は attempt1 artifact を保存したうえで solo rerun し、dedup 後の最終 verdict はすべて Pass である。
