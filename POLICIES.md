# POLICIES.md — synvelis

Status: Accepted  
Effective: 2026-12-11

## 1. 方針の適用と責務

- 本書は開発・検証・Issue完了の正本とする。各リポジトリのルートに置き、§1〜§6を完全に同期する。古いIssue・仕様・検証計画・運用資料と矛盾する場合は、現行方針に沿って是正する。製品契約の変更は別途判断する。
- Ruviform（RF）は独立した再利用可能なライブラリ／フレームワーク、AudioLens（AL）は解析製品、Synvelis（SV）はDAW製品の責務を担う。OS固有API・Handle、GPUI具象型、Plugin SDK等はAdapter内部に閉じ、公開契約をDriver-neutralに保つ。
- **Ruviformの起票済みIssueは、Consumerの即時利用や実証を待たず、着手可能になり次第、単独で設計・実装・検証してCloseする。** Consumerで現実に必要になるまで着手しないという判断は禁止する。YAGNIはIssueの対象外の投機的拡張を避ける原則であり、起票済みの共通基盤要件を保留する理由にしない。
- Consumer開発で見つかった機能・不具合・汎用化可能な契約や実装は積極的にRFへ還元する（Issue起票・責務に沿った実装移動）。両Consumerでの実証を前提としない。製品固有の意味論は各製品に残す。
- 公開API・公開契約の非破壊的変更はRF内の対象テストと契約検証で完了できる。Consumerの参照更新・独立評価は各Consumerで行い、RFの着手・マージ・Closeを止めない。破壊的変更では影響範囲を特定し、両Consumerの互換性を検討して必要な追従Issueを起票し、変更に必要な互換性検証を行う。いずれの場合も精度・性能・RT・既存契約を暗黙に弱めない。

## 2. プラットフォームと検証範囲

- Windowsをメイン開発環境とし、日常開発はWindowsでの対象機能の動作を基本とする。macOS/Linuxも設計対象とし、OS固有処理をPort/Adapter等で分離する。
- macOS/Linuxは対象CIでのネイティブBuild/Linkと実行可能な基本Headlessテスト（OS-L1相当）までを完了基準とする。未実行の実GUI・実OSデバイス・実Plugin等は現タスクの保留理由にしない。実利用時に見つかった問題は新規Issueで対応する。
- OS-L1はネイティブBuild/Link、単体・統合・Headless/RT/CLIテスト、必要Featureと製品Oracleを指す。GUI-L2は実OS Window・入力・Focus・描画、EXT-L3は本番OS API・実Plugin ABI・外部Protocol等の結合検証を指す。Plugin Hostの実行形態L0/L1とは別概念とする。
- Windowsで今回実装するGUI、Plugin Host、Audio/MIDI等の実動作は必要な範囲で確認する。初回から仮想OS Endpoint、正規ABIのTest Plugin、実Window Runner、制御可能なTest Serverを優先し、物理機材・市販Pluginは通常必須にしない。決定的Backend/Mock/Offscreenの成功を実OS API・実ABI・Native Dock・実GUIの成功に読み替えない。
- 仮想環境での成功は特定の物理機材・市販Plugin・未実測OS環境の互換性を保証しない。未構築環境や将来の追加検証は§4に従って切り出す。

## 3. 検証結果と証跡

- PRまたはIssue完了時は、実行した検証コマンド（またはテスト名）と結果の要約を記録すれば十分とする。追加の環境情報やSHA等は再現・調査に必要な場合に記録する。一律のOS別マトリクス、Fixture Hash、詳細な期待・観測結果の記録は要求しない。
- 実行済み・成功・失敗・未実行を区別する。既存のPass/Fail/NotRun/Unsupported等の語彙は必要に応じて利用できるが、未実行、Skip、環境不足、Feature無効をPassや技術的非対応とみなさない。CI greenだけで未実行のCaseを合格扱いしない。
- 独立Oracleを維持し、RFや一方のConsumerの成功を別のConsumerの成功として流用しない。未確認の範囲は必要に応じて短く明示する。

## 4. 着手・Issue・PR・完了

- Issueには目的、対象範囲、受入条件、検証方法を簡潔に記す。着手に不可欠な依存がある場合のみ明記する。OS別Required/Deferred表や複雑な依存分類を一律に要求しない。
- **対象スコープの実装、変更範囲のローカル検証、必要なWindows動作確認および該当するマージ前CIが完了したら、PRをマージしIssueを速やかにCloseする。** 実装完了後にDaily Full CIや別リポジトリの非破壊的な追従を待つ必要はない。
- 別OSの実動作、物理機材、未構築の外部環境、追加の製品受入・拡張等は必要に応じて別Issueへ切り出し、現在の実装IssueをOpenのまま残さない。スコープを分離する場合は未完了の内容と後続Issueを明記し、完了した範囲だけをCloseする。
- 対象スコープ内の既知の不具合・失敗・未実装を合格扱いしない。Windowsで実装中の実GUIやPlugin HostをMockだけで実動作完了と報告しない。実動作確認が未完了ならその機能を未確認として明示し、独立した後続Issueで扱う。必要な検証を暗黙に省略しない。
- Daily Full CIで後から検出した問題は新規修正Issue/PRで対応する。既存のマージ必須チェックは遵守するが、マージ後のDaily CIをIssue Close条件にしない。

## 5. ローカル検証とDaily CI

- ローカルでは変更対象packageと直接影響する範囲のチェック、単体・統合・回帰テスト、必要Feature、軽量な整形・静的検査を実行する（例: `mise run check <package>`、`mise run test <package>`）。対象テストの失敗をCIに委譲して完了扱いにしない。製品固有の精度・RT・状態整合性Oracleを維持する。
- 通常のmise `check`/`lint`/`test`/`build` はpackage指定を必須とする。全Workspace、全Feature Matrix、3OS横断、MSRV、長時間回帰等は既存の変更検知付きDaily Full CI／手動Full CIに委ねる。高リスク変更や原因調査では必要な範囲を追加検証する。
- `*-full` は検証範囲の名称であり、現在のOSでのWorkspace標準Feature範囲を指す。`verify-full` はリポジトリの全体検証を束ねる。Rust toolchain は `mise.toml` の pin（開発・CI 共通）を使う。CIは `MISE_ENV=ci` で Cargo `ci` Profile（dev継承、`debug = "line-tables-only"`、外部依存は `debug = "none"`、`incremental = false`）と `CARGO_INCREMENTAL=0` を使用する。通常ローカルは同じ pinned Rust と標準dev/test Profileを使用する。
- CIのfail-closed集約と必要OS-L1/Feature/Oracleを維持する。未実装のCI検証を実行済みとせず、必要な不足は既存レーンで補う。重複WorkflowやPR必須Full CIを一律に増設しない。Daily Full CIは継続的な回帰検出であり、Issue完了後の結果待ちを要求しない。
- 文書・Issue・ポリシーのみの変更はMarkdown・リンク等の軽量チェックのみとし、Rustの全体Build/Testは不要。CI設定等の変更には対応する構文・設定検査を行う。

## 6. 形式的検証の原則・検証粒度・検証境界

本セクションは、形式的検証（proptest / Kani / TLA+ / Lean 等）を明示的に対象とするタスク・重要Propertyにのみ適用する。通常の開発タスクにおいて形式的検証や事前設計ドキュメントの作成を強制するものではない。既存の対象テスト・保証契約の維持は通常開発でも必要とする。

### 6.1 共通原則

Property First、Risk Driven、Assurance Driven、Tool Fitを基本とする。必要十分な境界で実装に対応した検証を行い、保証範囲と限界を正確に示す。再実行可能性と検出能力を重視する。

### 6.2 検証粒度・境界

Propertyを単位に、必要な保証、実装・モデル、入力領域、依存・仮定・Boundを選ぶ。高リスク箇所では除外、残留リスク、補完検証、予算も必要に応じて記録する。Harness分割、入力分割、境界分割を区別し、保証範囲を暗黙に縮小しない。

### 6.3 手法選定・契約分解

固定的な手法の昇格順序を要求しない。生成入力はproptest、有界網羅はKani、状態機械・並行ProtocolはTLA+、数学的定理はLean、並行実行はloom、異常入力はFuzzing等を選択・併用する。Property Testと証明、モデルと実装の保証を区別する。上位Propertyの証明を主張するなら、下位契約とその接続条件も検証する。

### 6.4 健全性・検証可能性

反例を消すためにProperty・モデル・製品契約を弱めない。Stub/Mock、assume、Bound変更、cfg(kani)による置換等は妥当性と保証への影響を明示する。Unwinding Assertionsの無効化は原則行わず、例外は独立した妥当性根拠を要する。未証明領域をProof Passとしない。必要に応じて明示的状態、型制約、副作用分離、決定的実行、独立Oracleを採用し、精度・RT・公開契約を守る。

### 6.5 コスト・証跡・同期

検証コストを保証価値と釣り合わせ、必要に応じて粒度・境界・手法を見直す。Timeout/OOM/環境不足をProof Passとしない。検証コマンド、結果、保証範囲・仮定を記録し、実装変更に追従する。高リスク箇所では再現情報やMutationによる検出能力確認を推奨するが、一律の事前記録・Mutation証跡同期ゲートは設けない。既存の機械可読証跡を更新する場合はその形式と意味を保ち、未再検証の保証を検証済みと偽らない。

### 6.6 開発工程・管理場所・責務

本書を原則の正本、AGENTS.mdを導線、`docs/specs/formal-verification.md` をProperty・検証仕様、既存verifyスキルを実行・保守手順、src/tests/モデルを検証実装、miseを実行入口、evidenceを証跡とする。必要な場合に設計モデルを事前検証し、実装対象のproofは実装後に実行する。

RFは共通契約・実装・検証支援、AL/SVは製品固有Property・事前条件充足・独立Oracleを担当する。汎用化可能な契約・実装は積極的にRFへ還元し、両Consumerでの実証を待たない。Consumer検証のタイミングは§1に従う。形式的検証は実OS/GUI/ABI検証を代替しない。明示的に対象とした必須proofが未達なら成功としない。

## 7. Synvelis固有の適用

- Project/Track/Clip/Undo/Save、Playback/Export、Recording PCM/Mock/Fault、MIDI、Plugin State、DAW状態整合性、RT NoAlloc/NoBlock、Driver-neutral契約の独立Oracleを保護し、対象packageの単体・統合・回帰テストをローカルで通す。
- Windowsで今回実装するDAW実GUI、録音/モニター/OS MIDI、VST3/CLAP等のNative Plugin Dockは、必要な実Window・本番OS API・正規ABI Test Plugin/Native Editor経路で確認する。画素・Focus・入力等の既知の不具合を実動作完了とみなさない。
- RFの共通Test Runtime・仮想Endpoint・Test Plugin・実GUI Runnerを再利用し、DAWの状態・PCM・RT・操作結果はSynvelis独自のOracleで判定する。利用しないPlugin形式・機材は必須外とする。
- DAW固有の編集操作・UX・Recording Workflow・製品受入・RF参照更新はSynvelisのIssueで管理する。汎用化可能なTime/Graph/Device/Plugin/GUI Port・実行契約・テスト基盤は積極的にRFへ還元する。
