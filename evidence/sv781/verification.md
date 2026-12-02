---
id: "EVIDENCE-SV781CredentialResolver"
type: "evidence"
status: "completed"
title: "SV781 CredentialResolver 本番実装の検証証拠"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/781"]
---

# SV781 CredentialResolver 本番実装の検証証拠

## 対象

- Issue: <https://github.com/scarecrow173/synvelis/issues/781>
- 実装 commit: `ef7916e1394971570a977aa6904570486f7e290c`
- 最終検証 head SHA: `9b68c92ca5a91984c798ac217d135a5296d5d104`（`origin/main` `0c251e913c3ed05ea43e33ac0d7aee4694c9bd42` を取り込んだ merge commit）
- 補助証拠の head SHA 解釈: このファイル自体は evidence 専用の後続 commit に入る。上記はコードとテストを含む最終検証対象 head であり、evidence 追加による commit だけが PR head を進める。
- 環境: Microsoft Windows NT 10.0.26300.0, x64, rustc 1.99.1 (`58cf8f9c3`), cargo 1.99.1, mise 2026.11.2

## 実装概要

- `crates/synvelis-app/src/credentials.rs` に本番 `AssetCredentialResolver` を追加した。Windows では workspace 既存依存の `keyring` 経由で Windows Credential Manager を読む。macOS/Linux では平文ファイルや環境変数 fallback を作らず、`CredentialStoreUnavailable` + `RetryAdvice::Never` の typed unsupported として失敗する。
- OS store entry は service `synvelis/asset-credentials`、user は credential key UTF-8 bytes の lowercase hex SHA-256。resolver は `resolve` ごとに store を読み、resolved secret を cache しない。
- store payload は `synvelis-credential/v1` envelope（`state=active|revoked`、`expires-at=none|<unix-seconds>`、blank line、opaque `Authorization` header value）を decode する。prefix を持たない payload は externally provisioned な active raw credential として扱う。revoked/expired は `AuthExpired`、missing は `CredentialMissing`、store failure・malformed envelope は `CredentialStoreUnavailable` に分類する。
- `synvelis-library` に `ProviderErrorKind::CredentialMissing` / `CredentialStoreUnavailable` を追加し、retry advice、`std::io::Error` 変換、workspace の `kind_tag`・逆引き・`LibraryReason` wire code へ接続した。
- `SynvelisApp` が app-owned `Arc<dyn CredentialResolver>` を保持し、`synvelis-native` composition root で `AssetCredentialResolver::system()` を注入する。workspace の sync context、`ui_ops.rs` の direct job context、`LibraryViews::reconcile_jobs` の replay context に同じ Arc clone を接続し、project new/open/reload の backend rebind 後も再適用する。

## 受入条件との対応

| 受入条件 | 結果 | 証拠 |
| --- | --- | --- |
| Synvelis app 層に本番 `CredentialResolver` 実装があり、credential key から opaque credential を解決できる | Pass | `credentials::tests` 9/9 Pass。raw active entry、versioned envelope、digest user、uncached resolve を検証。Windows 実 store roundtrip 1/1 Pass |
| remote provider を利用する本番 app 経路で `ProviderContext.credentials` に同じ resolver が接続される | Pass | `same_resolver_reaches_sync_and_job_contexts_and_secret_is_not_persisted` Pass。project new/save/reload 後の browse（sync）と import worker fetch（job）で、いずれも probe provider が期待 resolver との `Arc::ptr_eq` と sentinel secret の一致を記録。`reconcile_jobs` context にも同じ `self.credentials` を接続 |
| missing/revoked/store unavailable が型付き error として伝播し、NotFound や一般的な失敗へ隠蔽されない | Pass | `credential_errors.rs` 6/6 Pass。`resolver_missing_revoked_and_store_unavailable_are_distinct` Pass。job ledger wire は `credential-missing` を terminal reason として保持 |
| Project・asset metadata・job ledger・journal・log に secret 本体が保存されないことを検査するテストまたは静的証拠がある | Pass | `same_resolver_reaches_sync_and_job_contexts_and_secret_is_not_persisted` が project info、library projection、job ledger wire、library import projection、project directory、import store directoryを sentinel secret で走査。`OpaqueCredential` debug redaction と credential error detail 非含有も検証 |
| headless test で resolver attach、成功、missing/revoked/store unavailable、redaction を独立 oracle で検証する | Pass | `credential_resolver.rs` は通常 lane で 5/5 Pass（OS store test は ignored）。in-memory store、credential-aware probe provider、job ledger/projection/artifact bytes を独立 oracle として使用 |
| OS credential store の実 OS 検証は実施した OSだけを Pass とし、未実施 OSは NotRun/Unsupported として記録する | Pass（記録） | Windows: Pass。macOS/Linux: 実 OS 検証 NotRun、credential store backend は本 slice では Unsupported（平文/env fallback なし）。下記 OS matrix 参照 |

## 実行証拠

canonical は mise 経由。cargo 直接実行は補助証拠と明記する。

| 検証 | OS / 環境 | 結果 |
| --- | --- | --- |
| `mise run fmt` | Windows 10.0.26300, rustc 1.99.1, mise 2026.11.2 | Unsupported（環境起因）, exit 1。`cargo fmt --all` 子プロセス起動が `os error 206`（ファイル名または拡張子が長すぎます）で失敗し、rustfmt は実行されない |
| `mise run fmt-check` | 同上 | Unsupported（環境起因）, exit 1。同じく `os error 206` で rustfmt は実行されない |
| `mise exec -- cargo fmt -p synvelis-library -p synvelis-workspace -p synvelis-app -- --check`（fmt の補助証拠。canonical = mise、ただし package-scoped cargo） | 同上 | Pass, exit 0。変更した 3 package の formatting は rustfmt check に一致 |
| `mise run check synvelis-library` | 同上 | Pass, exit 0 |
| `mise run check synvelis-workspace` | 同上 | Pass, exit 0 |
| `mise run check synvelis-app` | 同上 | Pass, exit 0 |
| `mise run check-app-native` | 同上 | Pass, exit 0。`synvelis-native` composition root を含む native feature typecheck |
| `mise run lint synvelis-library` | 同上 | Pass, exit 0 |
| `mise run lint synvelis-workspace` | 同上 | Pass, exit 0 |
| `mise run lint synvelis-app` | 同上 | Pass, exit 0 |
| `mise run test synvelis-library` | 同上 | Pass, exit 0。22 suite, 360 passed / 0 failed / 0 ignored。`credential_errors.rs` は 6/6 Pass |
| `mise run test synvelis-workspace` | 同上 | Pass, exit 0。44 suite, 539 passed / 0 failed / 1 ignored |
| `mise run test synvelis-app` | 同上 | Pass, exit 0。79 suite, 551 passed / 0 failed / 47 ignored。`credentials::tests` 9/9、`tests/credential_resolver.rs` 5/5 Pass（実 OS store test 1件は通常 lane で ignored） |
| `mise run test synvelis-app --test credential_resolver -- -- --ignored` | 同上, Windows Credential Manager | Pass, exit 0。`windows_credential_manager_roundtrip_opt_in` 1/1 Pass。一意な test entry を作成・resolve・削除した。最初の separator 不足 invocation（`-- --ignored`）は mise が separator を消費して cargo 引数 error となったため、test 本体の失敗ではなく invocation syntax error として再実行した |
| `mise run test-rt` | 同上 | Pass, exit 0。376 suite, 184 passed / 0 failed / 14 ignored（filter `rt_`） |

## RT 非干渉の証拠

- 変更した credential 接続点は `synvelis-workspace/src/library_ui.rs` の非 RT browse/preview/import/reconcile context、`synvelis-app/src/ui_ops.rs` の library job context、`synvelis-app/src/app.rs` / `src/bin/synvelis-native.rs` の composition/rebind に限定される。
- `crates/synvelis-player`、`crates/synvelis-app/src/engine.rs`、`crates/synvelis-app/src/host.rs` に対する `CredentialResolver|AssetCredentialResolver|ProviderContext.credentials|credentials.clone_from` の静的検索では一致なしだった。
- `mise run test-rt` は上記のとおり Pass, exit 0。RT audio callback・engine・player から credential store/network を呼ぶ変更は追加していない。

## secret 非保存と redaction の証拠

- sentinel secret は `Bearer sv781-sentinel-secret-do-not-persist`。
- app-level test は project info、library view projection、job ledger wire projection、library import projection、project directory、import store directoryを走査し、sentinel byte sequence がないことを確認した。project directory には project snapshot/sidecar 系 artifact、import store directory には import manifest/staging/media artifact が含まれる。VCS apply journal はこの credential lane では生成されないため dynamic scan 対象には現れないが、journal/log に入りうる error detail へ secret を含めないことを malformed/redaction oracle で検査した。
- `OpaqueCredential` の `Debug` は context を `<redacted>` とし、sentinelを出さない。
- resolver error detail は credential key と状態だけを含み、sentinel・stored payload・keyring 生 error text を含まない。malformed envelope test は detail に key が残り secret が残らないことを確認する。
- test probe は sentinel一致 boolean だけを記録し、observation へ secret を保存しない。

## OS credential store matrix

| OS | backend 要求状態 | 実 OS 検証 | 結果 |
| --- | --- | --- | --- |
| Windows | Windows Credential Manager（Required for this slice） | 実施。一意 entry を作成・resolve・削除 | Pass |
| macOS | 本 slice では backend 未実装（平文/env fallback なし） | 未実施 | Unsupported（設計）/ NotRun（実 OS lane） |
| Linux | 本 slice では backend 未実装（平文/env fallback なし） | 未実施 | Unsupported（設計）/ NotRun（実 OS lane） |

## 非主張と残件

- WebDAV/Git remote provider の production registration、remote sync/push/submit、OAuth/token refresh、sv#89 の browser/import UX、credential prompt UI は実装していない。既存 provider が `ProviderContext.credentials` から解決する境界のみを利用する。
- 現行 main に remote asset-library を呼ぶ CLI 経路はないため、CLI surface は新設していない。
- `CredentialResolver` 未接続の provider context に対する既存 provider 側 fallback は変更していない。production composition は resolver を接続し、resolver が返す missing/revoked/store unavailable は typed error のまま伝播する。
- macOS/Linux の credential store backend は未実装であり、平文ファイルや env fallback は意図的に追加していない。
- workspace-wide `cargo fmt --all` はこの Windows 環境の `os error 206` で起動できない。package-scoped rustfmt check のみ Pass とし、workspace-wide fmt は Pass と記録しない。
- docs index（`docs/**/README.md`）は更新していない。Coordinator が統合時に整備する。
- ローカル検証は変更範囲の検証であり、統合受入の成功ではない。統合検証は merge 後の対象 main SHA に対する必須 CI 証拠で確認する。
