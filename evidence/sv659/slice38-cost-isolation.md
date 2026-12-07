# slice38 cost isolation — `trailing::outcomes::p13_t00::first_accepted`

## 判定

初回 canonical selective Kani の Verification Time は 287.844330 秒で、300 秒 budget 内だが境界近傍だった。したがって spec に従い、solo rerun と Pass control の比較だけを行った。入力領域、assume、oracle、production seam、wire 検査順、payload copy、prefix replay、record comparison、unwind は変更していない。solver attribute の採用有無: no。

solo rerun は300秒境界を大きく下回り、初回の高costは再現しなかった。instance-specific variance として扱い、solver attribute は採用しない。 Pass control `p11_t00::first_accepted` は 77.035860 秒、solo rerun は 101.176926 秒だった。

## 実測比較

| lane | context | verdict | Verification Time | sampled tree peak RSS | sampled CBMC peak RSS |
| --- | --- | --- | ---: | ---: | ---: |
| initial target | `slice38-p13-t00-first-accepted` | Pass | 287.84433s | 5,106,504 KiB | 2,150,692 KiB |
| solo rerun | `slice38-cost-solo-p13-t00-first-accepted` | Pass | 101.176926s | 3,688,364 KiB | 2,150,480 KiB |
| Pass control p11_t00 | `slice38-regression-p11-t00-first-accepted` | Pass | 77.03586s | 3,693,420 KiB | 2,028,944 KiB |

sampled RSS は process monitor の sample 値であり exact peak memory ではない。runner 側の exact peak memory 計測と詳細 cause classifier は lease 外の残件である。

## 結論

default CaDiCaL の canonical selective Kani は Pass した。direct cargo/kani、solver probe、solver attribute、coverage への二重計上は行わない。cost 支配因は確定せず、今回の観測は入力長だけの単調な cost model を示さない。`p13_t00` accepted は 300 秒境界に近い初回観測があったため、次 slice でも再発リスクとして扱う。
