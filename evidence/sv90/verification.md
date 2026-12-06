# synvelis#90 — ALIB-06 WebDAV provider 検証記録

Issue #90 の検証記録を slice 毎に時系列で積む。各節は当該 slice の対象 SHA・OS・結果を記す。


## 2026-12-03 — Credential-real B3 closeout（production OS credential resolver）

対象: `e7096a1001be4aba5f900f9aba2e0551d4223303` 時点の main + 本 PR 差分。
OS: Windows x64（Git Bash）、Docker Engine 29.9.2 / Compose v5.6.1。
transcript: `docker-verify-transcript.txt`。

### 変更の要約

- `docker/webdav-probe` の provider 解決を env-backed `StaticResolver` から
  production `synvelis_app::AssetCredentialResolver::system()` へ変更した。
- `docker/.env` の user/password は `synvelis-credential/v1` envelope を持つ
  実行毎に一意な throwaway entry を Windows Credential Manager へ provision
  する bootstrap input に限定した。provider probe プロセスからは
  `WEBDAV_USER`/`WEBDAV_PASSWORD` を除去した。
- active/missing/revoked/wrong credential を `credential-check` で確認し、
  全終了経路で `credential-cleanup` を実行するようにした。macOS/Linux は
  plaintext/env fallback なしの typed Unsupported/NotRun のまま。
- probe lock の ruviform revision を root product lock と同じ
  `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` に揃え、`docker/verify.sh` に
  root/probe 両方が一意で一致しない場合に開始前失敗する fail-closed guard
  を追加した。

### 正規検証 lane（canonical = mise）

| コマンド | exit code | 結果 |
| --- | --- | --- |
| `mise exec -- cargo fmt --manifest-path docker/webdav-probe/Cargo.toml -- --check` | 0 | Pass |
| `mise exec -- cargo check --locked --manifest-path docker/webdav-probe/Cargo.toml` | 0 | Pass |
| `mise exec -- cargo test --locked --manifest-path docker/webdav-probe/Cargo.toml` | 0 | Pass（unit test 0 件、binary の compile/link 確認） |
| `mise run check synvelis-library` | 0 | Pass |
| `mise run test synvelis-library --test webdav` | 0 | Pass（60/60） |
| `mise run test synvelis-app --test credential_resolver` | 0 | Pass（5 passed・1 ignored opt-in） |
| `mise run test-rt` | 0 | Pass |
| `bash -n docker/verify.sh` | 0 | Pass |
| `mise exec -- prek run --all-files` | 0 | Pass |

### EXT-L3: Windows Credential Manager + Apache `mod_dav`

`bash docker/verify.sh` は exit 0・`verdict=PASS`。観測は transcript のとおり。

| 検証点 | 観測 | 結果 |
| --- | --- | --- |
| ruviform revision guard | root/probe とも `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` | Pass |
| active credential | `credential-check` が `success`、production resolver 経由の browse/stat/pin/verified-import が `PROBE ONLINE PASS` | Pass |
| missing credential | `CredentialMissing` に対応する `credential-missing` | Pass |
| wrong credential | server 401 を `AuthExpired` として `auth-expired` | Pass |
| revoked credential | envelope を revoked へ書き戻した後 `AuthExpired` として `auth-expired` | Pass |
| secret non-leakage | probe log に raw password と `Authorization` value がないことをスキャン | Pass |
| offline playback | WebDAV 停止後、保存済み bundle/blob だけで 2ch x 1536 frames が sample-exact | Pass |
| cleanup | active/wrong/missing の throwaway key が deleted/already-absent で冪等除去 | Pass |

macOS/Linux credential backend、実 network fault、他 server matrix、GUI、
fault matrix verdict は引き続き NotRun/Unsupported。統合検証は merge 後の
main SHA に対する必須 CI で行う。

## 2026-11-25 — producer 側残行収束 slice（timeout named test・実 server 実走）

対象 SHA（worktree HEAD）: `f8600b96`（検証時点の origin/main HEAD と同一。検証は
同 SHA + 本 PR 差分 — fixture/test/spec/evidence — のワークツリー状態で実施した。
commit 後の HEAD SHA は PR を参照）

OS: Windows 11（`x86_64-pc-windows-msvc`、Git Bash + Windows 版 curl/schannel）、
Docker Engine 29.9.2（Compose v5.6.1）、記録日: 2026-11-25

### 変更の要約

- `tests/common/webdav_fixture.rs` — `MockResponse::hold_open` を追加。応答 bytes
  を書き込んだ後、accepted connection を開いたまま応答を止める（server の stop
  flag まで保持）stall/silent peer を再現できる。既存の scripted 応答・TLS
  fixture・request 記録の挙動は不変。
- `tests/webdav.rs` — deadline/stall/cancel が型付き結果（silent 成功・hang・
  panic ではない）で返ることを固定する named test を追加。
- `docs/specs/alib-06-webdav-provider.md` — 現行実態へ同期（TLS opt-in 済み・実
  server lane の存在と本 slice の実測・外部 gate は NotRun/Deferred 維持）。

### 追加 test 一覧（`crates/synvelis-library/tests/webdav.rs`）

- `silent_response_head_fails_budget_typed` — silent peer（`hold_open` +
  空応答）に deadline 付き `stat` を投げ、deadline 超過で
  `ProviderErrorKind::BudgetExceeded` が型付きで返ること。server 側に request
  が届いている（peer は受信済みで応答だけを保留）ことを記録で併せて確認。
- `mid_body_stall_fails_budget_typed` — head + 先頭 chunk 応答後に残り body を
  保留する peer へ deadline 付き `open_pinned` を投げ、stream 途中の stall が
  `BudgetExceeded` で返ること（completion receipt にも型付き結果が残る）。
- `cancel_observed_inside_stalled_body` — `open_pinned` の reader に対し、
  配信済み prefix を `read()` で消費 → cancel → 残り stall body への `read()`
  が `ErrorKind::Interrupted`（内部 kind = `Cancelled`）で返ること。
  `read_to_end` は `Interrupted` を retry して `Ok(0)` に見せるため、reader
  contract を直接検証する。
- `https_silent_response_fails_budget_typed` — `MockTlsServer` + `hold_open`。
  TLS handshake 成立後の silent response head が同様に `BudgetExceeded` で
  返ること（`https_deadline_fails_during_tls_handshake` の handshake 中
  deadline に対し、本 test は handshake 後の応答待ちを固定）。

### 正規検証 lane（canonical = mise）

| lane | コマンド | exit code | 結果 |
| --- | --- | --- | --- |
| fmt | `mise run fmt` | 0 | Pass |
| fmt-check | `mise run fmt-check` | 0 | Pass |
| check | `mise run check synvelis-library` | 0 | Pass |
| lint | `mise run lint synvelis-library` | 0 | Pass |
| test | `mise run test synvelis-library` | 0 | Pass（`tests/webdav.rs` 59/59 — 新規 4 件を含む。同 package の他 suite 全て pass） |
| test-rt | `mise run test-rt` | 0 | Pass（workspace `rt_` 系 test 全 pass） |
| test-msrv | `mise run test-msrv` | 0 | Pass（workspace 全 test、rust 1.89.0） |
| build | `mise run build synvelis-library` | 0 | Pass |
| prek | `mise exec -- prek run --all-files` | 0 | Pass（全 hook Passed/Skipped） |

### 実 server lane（補助 lane — canonical = mise ではない）

`bash docker/verify.sh`（localhost の Apache `mod_dav` + TLS + Basic 認証。外部
network 不要）を実走 — 全体 **exit 0・`verdict=PASS`**。probe は worktree の
`crates/synvelis-library` を path 依存で build するため、検証対象コードは本
ブランチの実装そのもの。transcript: `docker-verify-transcript.txt`。

| lane | 観測 | 結果 |
| --- | --- | --- |
| compose 構文 `config -q` | exit 0 | Pass |
| 起動 `up -d --build`（certgen → webdav） | httpd Listen 8443 | Pass |
| 未認証 PROPFIND | `401`（Basic auth 強制） | Pass |
| PROPFIND Depth:1 | `207` multistatus・全 response に `getetag` | Pass |
| GET strong ETag | `ETag: "d2-6610e079ff4bc"`（weak `W/` なし） | Pass |
| If-Match（bogus） | `412` | Pass |
| If-Match（正しい validator） | `200` | Pass |
| Range `bytes=0-4` | `206` | Pass |
| probe `capabilities` | browse/stat/pin=ConditionalStrong/range_read/preview=Supported・access=ReadOnly | Pass |
| probe `browse`（`/library`） | 2 entries（`nested/` Container + `sample.txt` Asset）`coverage=Complete` | Pass |
| probe `stat` `/library/sample.txt` | `availability=Available`・`byte_len=210`（origin=Provider） | Pass |
| probe `pin` | `ConditionalStrong`/`StrongValidator`・validator=`"d2-6610e079ff4bc"`・precondition=IfMatch・expected_size=210 | Pass |
| probe `open_pinned` | 210 bytes 読了・`policy=IdentityBound{webdav-etag-if-match}` | Pass |
| probe `open_preview` `Range 0..16` | 16 bytes | Pass |
| negative: 誤 credential | `browse` が `Err(kind=AuthExpired)` — 実 server 401 を型付き化 | Pass |
| negative: foreign CA anchor | `browse` が `Err(kind=TlsVerification)` — trust pin が実効 | Pass |
| 停止 `down` | exit 0 | Pass |

producer 側の契約違反は見つからなかった（synvelis#634 型の実欠陥なし —
修正対象の発生なし）。

### 外部 gate（Pass 偽装しない）

| 項目 | 状態 | 後続 |
| --- | --- | --- |
| 実 WebDAV Server（Apache `mod_dav` + TLS + Basic）との適合 | Pass — 本 slice で `docker/verify.sh` を実走（上表） | — |
| 他 server 実装（SabreDAV/Nextcloud/IIS 等）・実 network 障害・Cross OS・fault matrix verdict 更新 | NotRun — docker lane は localhost のみ | synvelis#91（fault matrix Owner） |
| 実 OS credential store（`CredentialResolver` 本番実装） | NotRun — app 層の責務。test は `TestResolver` stub | 別 gate（専任 Issue 未起票） |
| 実 GUI・Offline Project Playback E2E・実録音/再生の非阻害 | NotRun | synvelis#89/#114 系 |
| Linux/macOS での lane 実走 | NotRun — 当環境は Windows のみ | 必要になった時点の実測 |
| ローカル検証≠統合検証 | — | merge 後の main SHA に対する必須 CI 結果が統合検証の証拠（Coordinator が確認） |

## 2026-11-24 — https/TLS opt-in slice（PR #625）

対象 SHA（worktree HEAD）: `7f4fd33`（branch `feat/90-webdav-tls-provider`、base `d151716e66d69e89cebbcd93aedb06f53c424906` — 検証時点の最新 origin/main と同一で取り込み差分なし）

OS: Windows（`x86_64-pc-windows-msvc`）、記録日: 2026-11-24

### 変更内容

- `WebDavProvider::request` が `url.scheme()` 毎に endpoint を選択 — `https` は `tls::session_for(&url, cx.tls.as_ref())` で `cx.tls` の trust root（未設定時は platform native store）から `TlsSession` を組み立て、`HttpEndpoint::new_tls` 経由で `http::send_endpoint` に送る。redirect hop 毎に再構築するため same-origin https redirect も同一 trust で処理する。http への silent downgrade はしない。
- `http.rs` の旧 `send`（https を `UnsupportedCapability` で拒否）を削除し、`send_endpoint` を全 caller の単一 entry point とした。
- `WebDavUrl::same_origin`（scheme+host+port 比較）により、https→http downgrade・http→https・別 port https は全て cross-origin として `InvalidRequest` で拒否される（既存契約のまま変更なし）。

### 追加 test 一覧（`crates/synvelis-library/tests/webdav.rs`）

- `https_dead_port_fails_typed_not_unsupported`（旧 `https_is_typed_unsupported` を新契約に更新 — dead port は `Offline` であり `UnsupportedCapability` ではない）
- `https_browse_and_stat_follow_plaintext_contract`
- `https_pin_and_open_pinned_keep_if_match_contract`（pin→`If-Match` conditional GET が TLS 上でも同一契約）
- `https_untrusted_ca_is_tls_verification`（foreign CA → `TlsVerification` + `RetryAdvice::Never`、error detail に秘密・URL を含まない）
- `https_native_roots_reject_self_signed`（`cx.tls` 未設定 → native roots が fixture CA を拒否）
- `https_same_origin_redirect_is_followed_over_tls`
- `https_downgrade_redirect_never_reaches_plaintext`（https→http redirect 拒否、credential 非転送）
- `https_cross_origin_redirect_never_reaches_other_origin`（別 port https redirect 拒否、credential 非転送）
- `https_deadline_fails_during_tls_handshake`（silent listener、handshake 中 deadline → `BudgetExceeded`）
- `import_verified_consumes_webdav_pin`（webdav pin → `import_verified` → SHA-256 blob 照合 → offline 再読）

### Verification lanes

| lane | コマンド | exit code | 結果 |
| --- | --- | --- | --- |
| fmt | `mise run fmt` | 0 | Pass |
| fmt-check | `mise run fmt-check` | 0 | Pass |
| check | `mise run check synvelis-library` | 0 | Pass |
| lint | `mise run lint synvelis-library` | 0 | Pass |
| test | `mise run test synvelis-library` | 0 | Pass（webdav.rs 52 tests 全 pass） |
| test-rt | `mise run test-rt` | 0 | Pass（rt_ 系 test 全 pass） |
| test-msrv | `mise run test-msrv` | 0 | Pass（workspace 全 test、rust 1.89.0） |
| build | `mise run build synvelis-library` | 0 | Pass |
| prek | `mise exec -- prek run --all-files` | 0 | Pass（9 hooks 全 Passed/Skipped） |

### 外部 gate（Pass 偽装しない）

| 項目 | 状態 | 後続 |
| --- | --- | --- |
| 実 WebDAV Server（SabreDAV/Nextcloud/IIS 等）・実 network・Cross OS 差・実 TLS capability matrix | NotRun — in-process fixture（`MockTlsServer`、rcgen fixture CA、IP SAN `127.0.0.1`）のみ検証 | synvelis#91（ALIB-REAL-04 fault matrix Owner）|
| 実 OS credential store（`CredentialResolver` 本番実装） | NotRun — app 層の責務。test は `TestResolver` stub | 別 gate（専任 Issue 未起票）|
| 実 GUI・Offline Project Playback E2E | NotRun | synvelis#89/#114 系 |

## 2026-12-01 — B3: 実 WebDAV からの Verified Import と停止後の headless 再生

検証対象は `cf6cf1de0ecbb52344a23a3d9fc9b81efce6b723`
（base `6a214985cc4d948db7cc9598630b6b4926256a34`）。
Rust の検証は同じ Rust 実装を含む `f1c54033` の作業ツリーから開始した。
ホストは Windows x64（`10.0.26300.9974`、Git Bash）。
Docker Engine `29.9.2`（Linux/amd64）、Compose `v5.6.1`、
Apache `httpd:2.4.71-alpine` を使用した。

### OS-L1 と補助チェック

下表の OS はすべて Windows。正規入口は `mise run`。

| コマンド | exit code | 結果 |
| --- | --- | --- |
| `mise run fmt-check` | 1 | Fail：この worktree では `rustfmt` 起動時に Windows `os error 206`。`--verbose` の表示上、起動行は 34,198 文字で、base checkout の 31,350 文字より長い。同じ base の元 checkout では正規コマンドが exit 0。 |
| `mise run check synvelis-player` | 0 | Pass：`--all-targets`。 |
| `mise run lint synvelis-player` | 0 | Pass：`--all-targets`、`-D warnings`。 |
| `mise run test synvelis-player verified_import` | 0 | コマンドは成功。58 テスト実行ファイルの名前フィルターに合致したテストは 0 件であり、非回帰の判定は NotRun。 |
| `mise run test synvelis-player --test verified_import` | 0 | Pass：8 件。共通入口の SHA-256 import・再生と、既存ローカル入口の保存・読み直し、undo/re-import、interrupted resume、negative を含む。 |
| `mise run test-rt` | 0 | Pass：`rt_` に合致した 179 件が成功、既存の ignore は 10 件。 |
| `mise exec -- cargo fmt -p synvelis-player -- --check` | 0 | Pass：変更クレートに限定した補助証拠。workspace の正規 fmt 判定とは別。 |
| `mise exec -- cargo fmt --manifest-path docker/webdav-probe/Cargo.toml -- --check` | 0 | Pass：独立 probe の補助証拠。 |
| `bash -n docker/verify.sh` | 0 | Pass：補助のシェル構文確認。 |

### EXT-L3: Apache `mod_dav`（補助、正規 mise レーン外）

Windows で `bash docker/verify.sh` を実行し、exit 0、
`verdict=PASS` を観測した。接続先固定後も外部環境に
`WEBDAV_URL=https://localhost:1` を設定して同じスクリプトを再実行し、
Compose 側のポートを使うことを確認した。各行は再実行の観測結果。

| 段階 | 観測 | 結果 |
| --- | --- | --- |
| `docker compose config -q`、`up -d --build` | exit 0。私有 CA と Basic 認証を設定したコンテナを起動。 | Pass |
| `sample.txt` の curl 契約 | 未認証 401、PROPFIND 207 と `getetag`、GET strong ETag、`If-Match` 不一致 412・一致 200、Range 206。 | Pass |
| `online`: WAV 選択・固定 | browse 3 件、`coverage=Complete`。`verified-playback.wav` を名前で選択、stat 4,140 bytes。`ConditionalStrong` / `StrongValidator`、ETag `"102c-6618af0d150e0"` と `IfMatch` を観測。 | Pass |
| `online`: 取り込みと保存 | `sha256:aba3fb1fdcb6534809e89964f856cd23d8ad44074e703a720d16493c8c81d042`。公開済み blob は fixture と完全一致し、WAV/PCM として 1,024 frames、2 ch、48 kHz をデコード。`Imported` → `Verified` の後にプロジェクトを保存。 | Pass |
| `online`: preview と拒否 | Range preview は先頭 16 bytes と一致。誤 credential は `AuthExpired`、foreign CA は `TlsVerification`。`PROBE ONLINE PASS`。 | Pass |
| `docker compose stop webdav` | exit 0。`ps --status running --quiet webdav` が exit 0、出力なし。 | Pass |
| `offline`: 再生 | WebDAV の接続設定と認証変数を除去して別プロセスを起動。保存済みの `Verified` と同じ SHA-256 を読み直し、`HeadlessDriver` の 2 ch × 1,536 frames（6 ブロック）が完全一致。出力 `[64,764)` は素材 `[13,713)`、範囲外は無音。`PROBE OFFLINE PASS`。 | Pass |
| `docker compose down` | exit 0。webdav/certgen コンテナと Compose ネットワークの削除を観測。 | Pass |

実サーバへの weak/missing ETag の注入、権限別 403、PUT/DELETE/LOCK、
実ネットワーク障害、他サーバ、Cross OS は NotRun。weak/missing ETag の
fail-closed は既存 in-process fixture の契約であり、この実行の結果ではない。
OS credential store、GUI、実録音/再生の非阻害、fault matrix の判定更新も
対象外。統合検証は merge 後の main SHA に対する必須 CI で行う。

検証中に公開された `origin/main` の `3dcf3d5d` も取り込んだ。この更新は
別 Issue の形式検証文書・証拠だけを変更しており、本レーンのコード・依存・
設定には差分がない。

## 2026-12-06 — WebDavProviderInfo contract closeout

検証 base: `64793031a1618494324113cff0cc26e203cdf94d`（検証前に取り込んだ最新 `origin/main`）。OS は Windows x64、正規入口は `mise run`。この slice は docker/probe を変更しないため `bash docker/verify.sh` は再実行していない。

### 変更内容

- `WebDavProviderInfo` と `WebDavProvider::provider_info` を additive public API として追加し、`synvelis-library` の crate root から re-export した。返却値は provider id、scheme、credential を含まない authority（port explicit）、root path、credential configured、TLS transport capability を持つ。
- `provider_info` は network connect・credential resolution・TLS handshake を行わない。`tls_available` は `https` connection の後続 call が verified TLS transport を使う静的 capability であり、server 到達性や handshake 成功の保証ではない。
- `webdav_provider_info_reports_scheme_and_auth` が HTTP/HTTPS scheme、authority、root_path、credential configured、no connect/no handshake、credential key 非露出を固定する。`webdav.rs` は 61 tests になった。
- spec/design/test-spec/knowledge/evidence を現行実装へ同期した。旧設計の `base`・公開 timeout 項目・`max_redirects=5` の記述は、現行実装の `url` フィールドと内部 const（connect 10s、stall 30s、poll 250ms、redirect 4）へ修正した。

### Verification lanes

| lane | コマンド | exit code | 結果 |
| --- | --- | --- | --- |
| fmt-check（canonical） | `mise run fmt-check` | 1 | InfrastructureFailure：`cargo fmt --all -- --check` が rustfmt 起動前に Windows `os error 206`（ファイル名または拡張子が長すぎます）で失敗。formatting 差分を示す出力ではない。 |
| fmt-check（検証専用 mirror） | `cd G:/sv90fmt && mise run fmt-check` | 0 | Pass。source/mirror HEAD はともに `64793031a1618494324113cff0cc26e203cdf94d`、working diff SHA-256 はともに `c930fd77b7eda743c19a308c74483a799632a9083980dc97fad11cf65640e2e5`、diff file count は 8 で一致。この記録後の `evidence/sv90` 追記は Markdown-only であり rustfmt 入力を変えない。 |
| check | `mise run check synvelis-library` | 0 | Pass。 |
| lint | `mise run lint synvelis-library` | 0 | Pass。 |
| WebDAV focused test | `mise run test synvelis-library --test webdav` | 0 | Pass：61 passed / 0 failed。`webdav_provider_info_reports_scheme_and_auth` を含む。 |
| library test | `mise run test synvelis-library` | 0 | Pass：22 suites、366 passed / 0 failed / 1 ignored。 |
| test-rt | `mise run test-rt` | 0 | Pass：395 test binaries を集計し、`rt_` に一致した 193 passed / 0 failed / 14 ignored。 |
| prek | `mise exec -- prek run --all-files` | 0 | Pass：9 hooks が Passed/Skipped。 |

CI run `47470561790`（workflow `ci`、head SHA `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`）は全 job success を read-only で確認済みである。この SHA は現行 base の祖先だが、merge 後 main の統合検証を置き換えない。ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果である。

### 外部 gate（Pass 偽装しない）

| 項目 | 状態 | 後続 |
| --- | --- | --- |
| fault matrix verdict・実 network fault・実 SSRF・Cross OS 実機 | NotRun/Unsupported | synvelis#91 系 gate |
| 実 GUI・Project Playback E2E・Browser/Import UX・実録音/再生 non-interference | NotRun | synvelis#89/#114 系 gate |
| production provider registration・credential prompt・CLI asset-library 経路・macOS/Linux credential-store backend・非 Apache WebDAV server matrix | NotRun/Unsupported | 各専任 gate |
| 実 WebDAV server lane | NotRun（この slice では docker/probe 不変のため再実行しない） | 既存 docker evidence は維持。変更後の実 server 再確認が必要になった時点で実施 |
