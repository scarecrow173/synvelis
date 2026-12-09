# sv936 fmt target ordering Windows UNC/prefix parity の検証記録

- 対象 Issue: `scarecrow173/synvelis#936`
- 対象ブランチ: `scarecrow173/sv936-fmt-path-order`
- base SHA: `17e8dec8bbc9cfa9ef319f02530f2465d8b88952`
- 実装 SHA: `15087a742ccbe4c642b623140800d8b351a91b92`
- ローカル OS/Arch: Windows 11 x86_64
- toolchain: rustc 1.99.1、cargo 1.99.1、rustfmt 1.10.0-stable、node v26.12.1
- 記録日: 2026-12-09 UTC

## 実装した修正

`tools/cargo-fmt-batched.mjs` は target path を生文字列や結合済み prefix 文字列で比較せず、Rust std::path の `PathBuf::cmp` が使う component 列へ分解して比較する。Windows prefix は std の declaration order（Verbatim、VerbatimUNC、VerbatimDisk、DeviceNS、UNC、Disk）と parsed server/share/drive 値で順序付け、normal component は Windows OsStr の WTF-8 byte ordering に合わせる。raw target ordering comparator は入力を canonicalize せず、canonicalization は inventory 側だけが行う。

unit fixture は disk、verbatim disk、UNC、verbatim UNC、DeviceNS、mixed prefix、server/share boundary、case、Unicode、長さ、dot/separator normalization、trailing slash を含む。Windows では fixture matrix を rustc で生成した直接 oracle と全組合せで照合する。recursive path dependency が drive/UNC をまたぐ metadata fixture は mock metadata と injected existence/canonicalization seam で順序契約を固定し、実 path を必要とする部分は従来どおり実 temp fixture と現行 workspace target identity で検証する。

## 検証 ledger

| command | result | evidence |
| --- | --- | --- |
| `mise run test-fmt-batched` | Pass、exit 0、12 passed / 0 failed。Rust direct oracle、UNC server/share boundary、prefix variant order、case/Unicode/length、cross-drive/UNC recursive mock metadata、batching cap、duplicate first-entry tie-break、edition stable partition、clean/violation/rewrite controls を含む | `lane-logs/test-fmt-batched.log.txt` |
| `node tools/cargo-fmt-target-identity.mjs evidence/sv936/target-identity.json` | Pass、exit 0、cargo 410、wrapper 410、missing 0、extra 0、target sequence / edition parity / within-edition order すべて match | `target-identity.json`、`lane-logs/target-identity.log.txt` |
| `mise run fmt-check` | Pass、exit 0、410 target roots、2 batches | `lane-logs/fmt-check.log.txt` |
| `node --check` × 3、`mise exec -- prek run --files ...` | Pass、exit 0 | `lane-logs/syntax-and-prek.log.txt` |
| Linux Docker smoke | Pass、exit 0、Node.js 18.20.4、unit tests 11 passed / 0 failed / 1 skipped、410 target roots、1 batch | `lane-logs/linux-docker-smoke.log.txt` |

Linux の 1 skipped は Windows だけで有効な generated Rust `PathBuf` oracle であり、Linux では Windows prefix semantics を host std::path で直接照合できないため NotRun である。同じ oracle は Windows の `mise run test-fmt-batched` で実行され Pass した。最初の Docker 試行は apt index 未取得で `nodejs` を解決できない環境エラー（exit 127）だったため、`apt-get update` を先に実行して再試行した。これは product defect ではない。

macOS は利用できないため NotRun、GUI-L2 / EXT-L3 は fmt 検証 wrapper の変更に関係しないため NotApplicable とする。
