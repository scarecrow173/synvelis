# slice58 lock-drift analysis — Cargo.lock ruviform rev a14dc135→60519d02

## 背景

slice58 の第1回 canonical lane は base `6d57971f`（ruviform pin `a14dc135`）の verified head `12e1723c40f19abf519cd7feb0d610d68b67e81e` で全て Pass した。lane 実行中に origin/main が `0cc5c9e5`→`d5725f2d` へ進み、PR #1000/#1002/#1005/#1006 の ruviform pin bump（`c7f9ed8d`→`050e469b`→`60519d02`）で `Cargo.lock` が変化した。`Cargo.lock` は measurement surface に含まれるため drift が発生した。

Coordinator は当初、影響分析を先に行い non-impact が証明できれば base `6d57971f` の lane 証拠を採用する判断 (c)→(a) を示した（msg_ec3b20625b37）。本書はその分析記録である。その後 Coordinator は判断を反転し (b)（msg_201f875836ae）——固定点規律と前例（`4ac44b7b`→`6d57971f` の同種 lockfile rev 変更による lane 無効化）との一貫性を優先し、影響分析の結果に関わらず origin/main `d5725f2d` への rebase と全 lane 再実行を指示した。以下の分析は判断材料として保存し、最終的な lane 証拠は base `d5725f2d` の再実行分を正本とする。第1回 base の artifact は `slice58-base-6d57971f/` へ退避した。

## 手順1: measurement surface の ruviform dependency closure

対象は journal/authorization proof harness を含む `synvelis-gateway` package の test target である。`mise run test`/`test-formal` は `cargo test --locked -p <package>` の per-package 入口であり、Kani lane は `KANI_PACKAGE=synvelis-gateway` で実行した。

```text
$ cargo tree -p synvelis-gateway --edges normal,dev,build --prefix none --target all | awk '{print $1}' | sort -u | grep '^ruviform'
ruviform-audio-core
ruviform-graph
ruviform-io-file
ruviform-media-core
ruviform-plugin-core
ruviform-video-core
```

`--all-features` 指定でも同一の6 crate であった。closure は推移的に閉じており、上記6件以外の ruviform crate は `synvelis-gateway` の normal/dev/build 依存のどこにも現れない。

## 手順2: upstream ruviform a14dc135..60519d02 の diff

```text
$ git -C <ruviform repo> diff --name-only a14dc135deed95d235e9c414f8fe54631c33cfa0..60519d022002566c737d53eb7994baef61b3cd4f | sed -E 's|^crates/([^/]+)/.*|\1|; s|^([^/]+)/.*|\1|' | sort | uniq -c
     22 evidence
      7 ruviform-audio-plugin-bridge
      2 ruviform-plugin-dock-test
      1 ruviform-plugin-test-vst3
```

触れた crate は `ruviform-audio-plugin-bridge`（vault retention、PR #1317 / Refs #1296）、`ruviform-plugin-dock-test`、`ruviform-plugin-test-vst3` の3件と `evidence/` のみであり、workspace root の `Cargo.toml`/`Cargo.lock` や共有 crate manifest の変更はない。

## 手順3: 積集合

closure 6件 `{audio-core, graph, io-file, media-core, plugin-core, video-core}` と upstream diff 3件 `{audio-plugin-bridge, plugin-dock-test, plugin-test-vst3}` の積は **empty** である。`ruviform-plugin-dock-test`/`ruviform-plugin-test-vst3` は test-only crate であり、closure 側の6 crate がそれらへ依存することも `cargo tree` 上確認できない（依存していれば closure に現れる）。

したがって pin bump `a14dc135→60519d02` が measurement surface に compile される ruviform code を変更しないことは技術的に確認できる。`synvelis-project`/`synvelis-library` の source 変更と `tests/prepare.rs` の `provenance` fixture 追従は surface 外であり、証明対象の `journal.rs` と `trailing::outcomes` は `synvelis_project`/ruviform 型を直接参照しない（pin の影響は推移的リンクに留まり、かつリンクされる6 crate の source は不変）。

## 決定の記録

技術的 non-impact は確認できたが、Coordinator は固定点規律の一貫性を優先して全 lane の再実行を指示した。理由は、`Cargo.lock` が measurement surface に含まれるのは「証拠が merge 後の状態と厳密に一致する」ことを保証するためであり、影響分析が正しく見えてもその規律を影響論で緩めることは規律の存在意義に反する、という判断である（msg_201f875836ae）。本分析はその判断の監査可能な記録として残す。

## 結論

base `6d57971f` の第1回 lane 証拠（全 Pass、coverage 793/607/186/0）は `slice58-base-6d57971f/` へ退避し、completion 証拠には使わない。impl commit を `d5725f2d` へ rebase し、freeze・selective Kani・native・mutation の全 lane を新 base で再実行した。固定点の主張は lane head→PR head の measurement surface diff empty を維持する。
