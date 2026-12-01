---
id: "DESIGN-VCSW05Resolve759"
type: "design"
status: "active"
title: "VCS-W05 競合解決と制御付き適用の設計"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-w05-resolve.md"]
  related: ["docs/designs/vcs-w04-merge.md", "docs/designs/creative-branch-design.md"]
---

# VCS-W05 競合解決と制御付き適用の設計

## Digest と属性単位の書き込み

`MergePlanSource` は、元の計画と、信頼済み `SnapshotResolver` で解決した固定入力を返すポートである。W05 は計画 digest と元の計画が保持する provenance を照合するため、同じ内容 digest でも端点の取得元が異なれば拒否する。W04 と同じ計算で計画を再生成し、元の計画に一致した場合にだけ、Base から各側への `SemanticChange` を使って投影から値を読む。取得元の認証や投影と元バイト列の照合は snapshot 読み取り側の責務である。

非競合の Ours 側の変更は既に Live にある。Theirs 側は検証済みの属性だけを書き換えるため、同じエンティティの Ours 側の独立した変更を上書きしない。`BothModified` は競合対象全体に対する選択であり、両側の変更属性の和集合に選択した値を使う。Manual は同じ属性集合の値をすべて指定する。親パスとその子がともに含まれるときは親で置き換える。属性値は VCS-02 の証拠と照合し、配列は要素単位でなく全体を扱う。

| 書き込み | 境界 |
| --- | --- |
| Project | 名前のみ。PPQN・テンポは対象外。 |
| Track / Lane / Clip / Note | 既存のスキーマ属性。所有者・所属先の変更は対象外。同じメンバーだけを並べ替える Track / Lane の順序変更は可能。 |
| Asset / MediaSource / MidiSource | 既存の属性を変更できる。MIDI note の集合と note 単位の書き込みは対象外。新たに参照する blob は VCS-05 の preflight に従う。 |
| 追加 | 所属要素のない Track / MidiSource、Note、Asset、MediaSource。未発行の ID に限る。 |
| 削除・復元 | 非競合 `Removed` と Live から削除する選択は `Unsupported(Removal)`。`DeleteVsModify` で既存の側を維持する選択は可能。Ours で既に削除した対象の復元、他の構造操作、未知の属性マッピングは `Unsupported(WriteSurface)`。 |
| 未確定事項 | 同一性・欠落・opaque state・schema/投影などを確定できなければ `Unsupported(Unverifiable)`。 |

`ResolveIntent` の `Debug` は常に伏字とする。`preview_fields` は信頼済み表示向けの明示的な読み取り口であり、返り値の `Debug` に値は出ない。receipt と journal の失敗行に含めるのは、結果分類や伏字済みの識別子だけとする。

## CAS と復旧

対象集合は、W04 の候補と解決可能な競合が参照するオブジェクトの和集合とする。VCS-05 の `target_fingerprint` で固定 Ours と Live を照合し、`ProjectController::apply` に Live Revision 付きコマンドを一回渡す。既存の VCS-05 entity writer を scratch 上で動かし、値が型付きスキーマで往復すること、Project の参照、blob 取得可否を検証する。検証が終わるまで ID も確定しない。対象外の Project 部分は置き換えない。

`ApplyJournal` の `Pending` / `Applied` / `Failed` と原子的な記録方式を再利用する。intent と Project ID の digest から `resolve-` 名前空間のキーを作る。キーは単一 Writer の履歴に対応する journal に記録し、Git 管理下に置かない。`Pending` の保存に失敗すればコマンドを開始しない。コマンドの後で記録に失敗した場合は `CommittedPending` として実際の効果を返す。

再送時に `Pending` かつ Live Revision が一つだけ進んでいれば、直前の Undo 状態から解決結果を再構成し、現在の Project 全体と一致する場合だけ terminal receipt を記録する。これは状態差に基づく照合であり、別の経路による同じ状態遷移の出所までは証明しない。Undo 履歴を失った再オープンや後続編集など、照合できない場合は `JournalIndeterminate` とし、再適用しない。
