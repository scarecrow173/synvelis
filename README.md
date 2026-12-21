<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/logo-dark.svg">
    <img src="assets/branding/logo.svg" alt="Synvelis" width="440">
  </picture>
</p>

# Synvelis

**Synvelis（シンヴェリス）** は、作曲・録音・編集・ミキシング・サウンドデザインを統合する、Rust製の汎用デジタルオーディオワークステーション（DAW）を目指すプロジェクトです。

> **音の流れが見える。創作の可能性が広がる。**  
> ※ コンセプトを検討するための暫定的なメッセージです。

## Vision

Synvelisが目指すのは、通常の制作作業を直感的に進められ、必要なときには音声・MIDI・ルーティング・パラメータ制御の**構造と関係性を理解できるDAW**です。

従来型のタイムライン、ミキサー、プラグイン画面を制作の中心に置きつつ、信号経路や制御関係を必要な粒度で確認できる体験を検討しています。

- **Create — 制作する：** 作曲から書き出しまでを、一貫した制作フローで行う。
- **Understand — 理解する：** トラック、バス、プラグイン、オートメーションなどのつながりを把握する。
- **Refine — 調整する：** 意図しない挙動の発見や設定の改善を、把握可能な情報に基づいて進める。

「すべてをノードベースにする」のではなく、**必要な構造を必要なときに見せること**を重視します。

## Design principles

以下は製品設計の基本原則として検討しているものです。

| 原則 | 意味 |
| --- | --- |
| **Connected** | トラック、信号経路、制御元、影響先の関係を把握できる |
| **Transparent** | 設定、観測結果、推定、観測できない状態を区別する |
| **Flexible** | 特定の制作ジャンルやワークフローを強制しない |
| **Reliable** | リアルタイム処理の安定性、非破壊編集、データ保護を重視する |

[制作画面と機能の設計で迷ったとき](docs/product-decisions.md)

### 構造と変化の理解

制作環境の状態を調べるときに、次の問いへ答えられることを目指します。

- **Where：** どのトラック、バス、ノード、パラメータで起きたか。
- **What：** どの値や信号の状態が変わったか。
- **Why：** 既知の制御元や接続関係は何か。
- **How：** どの経路・順序・変換を通じて適用されたか。

第三者製プラグインの内部処理など、ホストから観測できない情報まで説明できることは保証しません。

## UI / UX direction

標準的なDAW操作と、必要に応じて展開できる構造表示を組み合わせます。

1. **通常表示：** Arrangement、Timeline、Mixer、Pluginなどの制作画面。
2. **関係表示：** 選択対象の入力元・出力先・制御元・影響先の強調。
3. **構造表示：** Bus、Send、Sidechain、エフェクトチェーンなどの信号経路。
4. **詳細・診断表示：** 取得可能な制御値、処理状態、レイテンシや負荷などの情報。

Signal Flowをノードとして表示する案と、選択対象の関連情報を示すContext Inspectorを検討しています。これらは**初期UIの方向性**であり、最終仕様ではありません。

制作中は画面を行き来しても、どの音を聴き、どこを編集していたかが分かる配置を優先します。ウィンドウやモニターをまたいで表示を分けても、経路を調べるだけで編集対象が変わらないことを大切にします。

## Planned capabilities

長期的には次の制作領域を扱う方針です。実装済み機能の一覧ではありません。

| 領域 | 検討している機能 |
| --- | --- |
| 制作・編集 | マルチトラック、非破壊オーディオ編集、MIDIノート編集 |
| 録音・再生 | オーディオ録音、ソフトウェア音源、Transport |
| ミキシング | Mixer、Bus、Send / Return、Sidechain |
| 制御 | Automation、Modulation、パラメータ関係の表示 |
| 拡張 | オーディオプラグイン、将来的なスクリプティング |
| 仕上げ | オフライン書き出し、マスタリング向けの制作フロー |

初期バージョンから全機能を揃えるのではなく、**小さな制作ワークフローを端から端まで成立させる**方法で段階的に開発する予定です。

## Architecture direction

Synvelisは、汎用マルチメディアフレームワーク **[Ruviform](https://github.com/scarecrow173/ruviform)** を利用する**独立したDAWアプリケーション**という構想です。

- **Synvelisの責務（合意済み）：** プロジェクト、トラック、クリップ、Take/Comp、Project PPQN設定（既定960）、制作操作、DAW固有のUI・状態管理・保存形式。
- **Ruviformの責務（合意済み）：** Rational Beat/TempoMap、汎用Graph/Media、オーディオ入出力、DSP、RT処理、Plugin Host、Probe/UI基盤などの再利用可能な能力。
- **境界（合意済み）：** SynvelisのSemantic ProjectとRuviformのGraph IR/Audio Execution、Timed Event、Plugin Adapter、Media Output、Observabilityを分離。具体API・新crate・RT所有方式はPoCで確定する。

RuviformにcrateやAPIが存在することは、SynvelisのDAW要件への適合を意味しません。実装と契約を確認しながら統合方針を決めます。

Ruviformを共通基盤とする **[AudioLens](https://github.com/scarecrow173/audio-lens)** は独立した音声解析ツールであり、Synvelisへの統合は現在の方針ではありません。

設計上の判断と未完了の作業は [設計の索引](https://github.com/scarecrow173/synvelis/issues/22) と [Issue 一覧](https://github.com/scarecrow173/synvelis/issues) で追跡します。

## Development roadmap

以下は**検討中の順序**です。日程や完成範囲を確約するものではありません。

1. **Product definition：** 製品価値、主要ワークフロー、対象ユーザーと非目標の明確化。
2. **Architecture validation：** プロジェクトモデル、音声処理、表示の整合性を最小の垂直スライスで検証。
3. **Initial DAW：** マルチトラック再生、基本編集、ミキシング、プロジェクト保存などを順次統合。
4. **Practical alpha：** MIDI、音源、録音、プラグイン、Undo/Redo、書き出しなどを整備。
5. **Experience & reliability：** 高度なルーティング、制御関係の表示、安定性・互換性を強化。

## Getting started

前提：`git` と [mise](https://mise.jdx.dev/) がインストールされ、このリポジトリへのアクセス権があること。

```sh
git clone https://github.com/scarecrow173/synvelis.git
cd synvelis

mise install
mise run setup
```

`mise run setup` はAPM依存関係の復元、`prek`のフック導入、リポジトリローカルのGit LFS設定を行います。必要に応じて、`mise exec -- prek run --all-files` で設定済みのフックを実行できます。

`mise run dev-ui` は GPUI 版を起動し、`mise run build-app` は `synvelis-native` をリリースビルドします。どちらも TypeScript のビルドは不要です。

テスト fixture の出力先は `SYNVELIS_TEST_TMP` で変更できます。`mise run test <package> --test-tmp <dir>` は同じディレクトリをその実行へだけ適用し、環境変数より優先します。どちらも未指定なら従来どおり OS の一時ディレクトリを使います。`--test-tmp` は fixture を生成するローカルのテスト系タスク全体で同じ意味で受け付けます(cargo lane・`run-l1-fixture-test` / `run-tim04` 系・`node --test` の静的スイート・`bench-frozen` を含む)。node 側ハーネスは `tools/test-tmp.mjs` を通じて環境変数を読むため、export 済みの値はそのまま継承されます。`run-tim04.mjs` がロック済み artifact をコピーする一時 staging もテスト fixture と同じ境界としてこの変数に従います。`verify-full` などの集約 lane では、タスク先頭で export された環境変数が各子 lane の `mise run` へ継承される形で転送されます。例外は `test-formal-kani` で、検証が WSL2 側へ越境するためネイティブパスの翻訳が意味を持たず、非対応です。パスは絶対パスで指定してください。Windows では fixture の入れ子が深いテストがあるため、MAX_PATH(260 文字)を超えない短いベースディレクトリを選んでください。`--test-tmp` は mise タスク側で絶対パスへ正規化しますが、環境変数へ直接相対パスを指定した場合はテストプロセスのカレントディレクトリ(cargo test ではクレートルート)基準で解決されるため、クレートごとに出力先が変わります。

[Rust クレート](crates/)・[ネイティブUI](crates/synvelis-app/src/bin/synvelis-native.rs)・[開発と検証](POLICIES.md)・[実行タスク](mise.toml) を参照してください。

## License and name

**ライセンスは未決定です。** 現時点で本リポジトリに`LICENSE`ファイルはありません。公開・再利用・再配布に関する条件は、ライセンス決定後に明記します。

「Synvelis」は *Synthesis*（合成・創造）と *Visibility*（可視性）を組み合わせる意図で採用したプロジェクト名です。商標・類似名称・ドメインの調査は完了していません。

<!-- Disposable PR docs qualification marker. -->
