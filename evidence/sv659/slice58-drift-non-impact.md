# slice58 lock-drift non-impact proof — Cargo.lock ruviform rev a14dc135→60519d02

## 背景

slice58 の canonical lane は base `6d57971f`（ruviform pin `a14dc135`）の verified head `12e1723c40f19abf519cd7feb0d610d68b67e81e` で実行した。lane 実行中に origin/main が `0cc5c9e5` へ進み、PR #1000/#1002/#1005/#1006 の ruviform pin bump（`c7f9ed8d`→`050e469b`→`60519d02`）で `Cargo.lock` が変化した。`Cargo.lock` は measurement surface に含まれるため、Coordinator 判断（msg_ec3b20625b37）に従い、rebase+全 lane 再実行の前に「upstream diff が測定面の compiled code に影響しない」ことを証明する。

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

したがって pin bump `a14dc135→60519d02` は measurement surface に compile される ruviform code を一切変更しない。`synvelis-project`/`synvelis-library` の source 変更と `tests/prepare.rs` の `provenance` fixture 追従は surface 外であり、証明対象の `journal.rs` と `trailing::outcomes` は `synvelis_project`/ruviform 型を直接参照しない（pin の影響は推移的リンクに留まり、かつリンクされる6 crate の source は不変）。

## 結論

lock drift は測定面に対して inert と証明できたため、Coordinator 判断 (a) に従い base `6d57971f` の verified head `12e1723c` の lane 証拠をそのまま使い、PR を作成する。merge 時の `Cargo.lock` は main 側（`60519d02`）を取り込むが、compiled code への影響がないことを本証明で示す。lane の再実行は行わない。固定点の主張は lane head→PR head の measurement surface diff empty を維持する。
