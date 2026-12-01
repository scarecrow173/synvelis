# TIM-03 Stateful 境界と State/Unload の検証

`Refs #127`。この差分は Issue 全体ではなく、Windows OS-L1 の Stateful 境界とライフサイクルを検証する。ローカルの合格を製品受入には用いない。統合検証は Coordinator が統合後の main SHA で確認する。

## 実行環境

- 検証対象: `5c12c8f8aa1c9847955b8503b8f63cb31b06b807`。実装コミットを検証し、実行後にこの証跡を追加した。
- 起点 `origin/main`: `825e64b59a3eef242c01c496aa5ff9c7271fb0d4`。
- Ruviform: `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`（`Cargo.lock`）。
- Windows x86-64 `10.0.26300.9974`、`rustc 1.99.1 (58cf8f9c3 2026-10-13)`、`x86_64-pc-windows-msvc`、通常 dev/test profile。

## 境界の判定

正規入口 `mise run test-tim03-stateful-boundary` は runner のビルド後に、VST3 と CLAP の実 ABI テストを直列で実行した。2 件成功、失敗・ignored・filter は各 0 件。`matrix.jsonl` の各形式について境界 11 行とライフサイクル 1 行が Pass、`W=100` / `offset=100` の 1 行が NotRun。後者は半開区間 `[0,W)` の外なので `OffsetOutOfWindow` と記録し、末尾へ clamp していない。両形式の完走マーカーが各 1 個なければ正規入口は非ゼロで終了する。

両形式の固定リビジョンには `test_stateful` descriptor と、正規化値 `n` から plain gain `2n`、各フレームで `out = in × gain` となる DSP がある。根拠は Ruviform の `ruviform-plugin-test-{vst3,clap}/src/stateful.rs`。プロジェクトの PPQN 480、tick 1 の 93.750 BPM、48 kHz から、tick 1 以降の 1 tick を 64 frame と算出した。生産経路は `ProjectOp` による tempo map、media、Automation の編集と、`control_apply_transport` の SetLoop/Seek/Play および連続する 2 窓の Automation 適用である。直接 endpoint、呼出側作成の `TransportInfo`、子プロセスへの値注入は使っていない。

Event oracle は各窓の `call_start + frame_offset` を入力スケジュールの物理フレームと照合する。PCM oracle は ±0.25 の入力に固定ゲイン 1.0、0.5、1.5 を独立に適用し、L1 の 2 窓分の遅延後から自然ループ折返しの後まで全比較区間の両チャンネルを照合した。State は 2 つの窓の間で取得した。ループ位置はホストの観測値で照合しており、`test_stateful` がプラグイン内部で音楽時刻を解釈することは主張しない。

`matrix.jsonl` は runner、解決済み／配置済み fixture のパスと SHA-256、および子の provenance による実ロード SHA-256 の一致を記録する。runner と配置済み fixture のハッシュは行列の実行前後で照合した。runner と fixture は別バイナリなので相互のハッシュ同値は求めない。artifact 不在、stale sibling、継承された子の検索先 override、不一致は失敗として扱う。

## State と世代の判定

既存の composition は State 用のハンドルを公開していたが、同一ホストに対する State 呼び出しは公開していなかった。承認を得て `composition.rs` に非 RT の取得口を追加した。ハンドル、processor、RT 観測済み routing generation の組が一致した場合だけ、所有するホストへ provenance と ad-hoc State を問い合わせる。既存 composition の振る舞いは変更せず、ホストの参照や任意のホストコマンドは公開しない。

ライフサイクル行では State → `RemoveProcessor` → RT による世代切替 → 旧ハンドル消滅および State/transport の拒否 → undo による再 attach → State/Process を確認した。この行には processor を参照する Automation を付けない。参照が残る project では `RemoveProcessor` が参照整合性検証で拒否されるためであり、Automation は独立した境界行で実測した。空になった plugin control surface は transport を `NoFrameBase` で拒否し、State は `InvalidHandle` で拒否した。再 attach 後も、新世代と旧ハンドル、旧世代と新ハンドルの組は拒否された。試行した旧世代・旧 instance への誤配送は各 0 件。再 attach 後は ABI・artifact・descriptor・adapter revision が一致し、instance token は変化した。

## 正規コマンド

`canonical-verification.jsonl` に、全 12 件の正規コマンドの判定、終了コード、実行時刻を記録した。

- `mise run fmt-check` は Windows の `os error 206` で rustfmt を起動できず、InfrastructureFailure。変更 Rust ファイルに対する scoped `rustfmt --check` は成功した。補助証拠であり、正規 fmt の Pass ではない。
- `mise run check-ruviform-rev` は worktree にコピーされた UI vendor の REV `20a24a66ee90f4d462224391e78c10c93f4f31ba` が `Cargo.lock` と一致せず、InfrastructureFailure。vendor は作業範囲外のため変更していない。同期後に再実行が必要である。この検査は実 ABI のロード時ハッシュ照合とは別である。

## 判定対象外

- State payload は非空と取得時の provenance だけを確認した。TIM-04（`synvelis#128`）の State 保存品質・roundtrip 品質には `Pass` も `Fail` も付けていない。
- Endpoint オブジェクトの detach receipt と同一オブジェクト再 attach の検証は Unsupported。グラフからの retirement と新規 instance の取得を別の結果として記録した。
- 同一プラグイン内の同時イベント順、同一窓の複数 Automation、precision certification / CapabilityMatrix、Coordinated State は NotRun。
- Formal Verification、GUI-L2、EXT-L3、macOS/Linux runtime、AudioLens cross-consumer、全体 `*-full`、Feature Matrix、MSRV は NotRun。この差分の対象に含まない。
- docs index は編集・再生成していない。Worker は merge・Issue close を行わない。
