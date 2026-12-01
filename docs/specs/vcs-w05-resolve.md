---
id: "SPEC-VCSW05Resolve759"
type: "spec"
status: "active"
title: "VCS-W05 競合解決と制御付き適用"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/759"]
  related: ["docs/specs/vcs-w04-merge.md", "docs/specs/vcs-integration.md"]
---

# VCS-W05 競合解決と制御付き適用

`ResolveIntent` は、W04 の計画 digest、競合行ごとの選択、Live Revision、対象集合の fingerprint、空白でない承認票を指定する。計画を編集した JSON は受け取らない。保存した計画の端点と固定 snapshot の provenance が一致し、比較スコープから再計算した計画が元の計画に一致する場合だけ比較結果を使う。

競合行は計画内の番号、競合種別、Base / Ours / Theirs のエンティティ証拠、Manual で編集できる属性を持つ。選択は `Base` / `Ours` / `Theirs` / `Manual` のいずれかであり、既定値はない。未選択があれば `Unresolved` とする。同一性や投影を確定できない行には、選択があっても適用しない。GUI・CLI・headless は共通の読み取り専用投影を使用できる。UI は第二の Project 正本を持たない。

適用先は Ours を反映した Live Project である。対象集合の fingerprint が Ours、承認時の値、現在の Live の三者で一致し、Live Revision が期待値に一致するときだけ適用できる。競合選択と独立した変更を一つのコマンドにまとめる。適用すると Undo を一件積むが、実効差分がなければ `NoChange` とし、Undo も Revision も進めない。

適用可能な範囲は [設計](../designs/vcs-w05-resolve.md) に定める。削除候補と、削除を選んだ `DeleteVsModify` は `Unsupported(Removal)` とし、適用可能な別の候補も含めて何も変更しない。参照整合性または Manual のスキーマ検証に失敗した場合は全変更を破棄する。

同じ intent の再送は、確定済みなら最初の receipt を返す。receipt は Revision、結果、効果、journal ID を記録するが、承認票や生の差分値は含めない。適用は Saved HEAD、Git HEAD・index・worktree、engine/RT を変更しない。保存と Git 操作は別のコマンドである。
