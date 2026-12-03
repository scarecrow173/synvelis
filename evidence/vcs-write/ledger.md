# VCS write fault matrix の現 SHA 再検証

対象リポジトリは `scarecrow173/synvelis`。基準 main は `11b4ebc6cb572b3f0b490b5b48b404583fde4409`。
今回のテストコード SHA とコマンド別の OS/Arch・時刻・exit code は [checks.json](checks.json) に記録する。
検証は Windows x64、Rust 1.99.1、Git 2.54.0.windows.1、既定 Feature、temp repo/bare remote で実行する。

最終 verdict は検証後に追記する。#760 は未受入。旧 `evidence/sv760/` と #97 の結果は今回の Pass へ転記しない。
