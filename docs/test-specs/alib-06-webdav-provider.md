---
id: "TESTSPEC-alib06"
type: "test-spec"
status: "approved"
title: "ALIB-06 WebDAV File-Server Provider — テスト仕様"
created: "2026-11-09"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  verifies:
    - "docs/specs/alib-06-webdav-provider.md"
    - "docs/designs/alib-06-webdav-provider-design.md"
  verified-by:
    - "crates/synvelis-library/tests/webdav.rs"
    - "crates/synvelis-library/tests/common/webdav_fixture.rs"
---

# ALIB-06 Test Spec

`crates/synvelis-library/tests/common/webdav_fixture.rs` が
`TcpListener` の in-process server で in-memory tree に対し
PROPFIND/GET/HEAD を提供し、auth・redirect・chunked・
stall・disconnect・ETag 変種・大 collection を再現する。
同 fixture の `MockTlsServer`（rcgen の fixture CA と
IP SAN leaf）が `https://127.0.0.1` の TLS handshake を
in-process で再現する。`tests/webdav.rs` が
`AssetProvider` 契約・ETag/If-Match・Range・bounded
listing・failure 分類・redaction・import 接続・https/TLS
opt-in を検証する。in-process fixture の対象外は実 WebDAV server・
実 network・実 OS credential store・GUI だが、docker lane では Windows
Credential Manager と production resolver を通す実 server 結合を別途
検証する。macOS/Linux credential backend は NotRun/Unsupported のまま。

## Feature: Metadata-first browse/stat

- Rule: PROPFIND Depth:1/0 で collection を列挙・観測。
  paging 非対応のため bounded listing であり、打ち切りは
  `Coverage::Partial`、全件列挙を偽装しない。
- Example: `browse_root_lists_collection_entries`（dir/
  file 分類・facts 観測）、`browse_subtree_via_locator`、
  `stat_reports_file_and_collection_facts`、
  `browse_large_collection_is_bounded_partial`（
  `max_entries` 超 flat dir → Partial + window cursor）、
  `browse_rejects_file_scope_and_escape_locator`。

## Feature: Strong ETag pin / fail-closed

- Rule: strong ETag（`W/` なし・ASCII entity-tag）のみ
  `ConditionalStrong{StrongValidator{IfMatch}}` で pin。
  weak/なし/Last-Modified のみは `UnsupportedCapability`。
- Example: `pin_strong_etag_produces_if_match_proof`、
  `pin_weak_etag_is_unsupported`、`pin_missing_etag_is_
  unsupported`、`pin_uses_getcontentlength_as_expected_
  size`、`pin_rejects_container`、`etag_grammar_rejects_
  ctl_and_obs_text`（unit）。

## Feature: Conditional read（If-Match）

- Rule: `open_pinned` は `GET`+`If-Match`。412→
  `PreconditionFailed`、応答 ETag 不一致→`SourceChanged`、
  pin 後の resource 変更は Verified に昇格しない。
- Example: `open_pinned_sends_if_match_header`（wire 記録）、
  `etag_changed_after_pin_returns_412`、
  `response_etag_mismatch_is_source_changed`、
  `pinned_fetch_verifies_size_and_reports_digest`。

## Feature: Range / Preview

- Rule: Range 対応 server は 206、非対応は 200 → bounded
  discard。byte budget を超えない。preview は Unverified。
- Example: `preview_range_206`、`preview_range_ignored_
  bounded_discard`、`preview_without_range_bounded`、
  `preview_range_over_budget_rejected`。

## Feature: Failure 分類

- Rule: auth revoke・offline・HTTP error・timeout・
  mid-transfer disconnect・cancel が typed error。
  NotFound に隠さない。
- Example: `auth_revoked_returns_auth_expired`、
  `forbidden_returns_permission_denied`、`not_found_is_
  not_hidden`、`server_5xx_is_transient`、
  `stall_times_out_transient`、`mid_transfer_disconnect_
  fails_typed`、`cancel_during_fetch_is_cancelled`、
  `cancel_during_stall_is_cancelled`。

## Feature: Security / redaction

- Rule: credential を URL/locator/provenance/log/error
  detail に残さない。cross-origin redirect で
  `Authorization` を転送しない。path traversal・
  confinement escape を拒否。
- Example: `credential_not_in_locator_or_error`、
  `cross_origin_redirect_strips_authorization`、
  `same_origin_redirect_keeps_authorization`、
  `https_downgrade_redirect_never_reaches_plaintext`、
  `https_cross_origin_redirect_never_reaches_other_origin`、
  `path_traversal_and_encoded_dotdot_rejected`、
  `locator_outside_root_path_rejected`、
  `url_rejects_userinfo_query_fragment`。

## Feature: Redirect follow

- Rule: same-origin `301/302/307/308` + `Location` を hop
  上限内で follow（`303` は GET のみ）。redirect 先の
  trailing slash は collection の wire 綴りとして保存し
  （RFC 4918 §5.2 — slash 付与 301 の ping-pong で
  `too many redirects` に潰れない）、confinement は
  locator canonical 形で判定し、credential の
  same-origin 境界は origin 照合であって path 綴りに
  依存しない。
- Example: `same_origin_redirect_is_followed`、
  `collection_slash_redirect_is_followed`（`/x` → `301
  /x/` の request path 記録が `["/x", "/x/"]`）、
  `collection_slash_redirect_merges_relative_location`
  （slash 付き base からの相対 `Location` merge）、
  `collection_slash_redirect_judges_decoded_spelling`
  （`%2F` は decode 1 回後の綴りで判定）。

## Feature: HTTPS / TLS opt-in

- Rule: `https` origin は `ProviderContext::tls` の trust
  root で verified TLS handshake する（未設定時は
  platform native store）。foreign CA は
  `TlsVerification`（`RetryAdvice::Never`）で fail-closed
  となり、error detail に秘密や URL を残さない。
  https→http downgrade・別 port の https を含む
  cross-origin redirect は拒否し、deadline は handshake
  中も `BudgetExceeded` で効く。
- Example: `https_browse_and_stat_follow_plaintext_contract`、
  `https_pin_and_open_pinned_keep_if_match_contract`、
  `https_untrusted_ca_is_tls_verification`、
  `https_native_roots_reject_self_signed`、
  `https_same_origin_redirect_is_followed_over_tls`、
  `https_downgrade_redirect_never_reaches_plaintext`、
  `https_cross_origin_redirect_never_reaches_other_origin`、
  `https_deadline_fails_during_tls_handshake`、
  `https_dead_port_fails_typed_not_unsupported`。

## Feature: Provider info

- Rule: `WebDavProvider::provider_info` は network connect・
  credential resolution・TLS handshake を行わず、scheme・
  credential を含まない authority・root_path・
  `credential_configured`・`tls_available` を返す。
  `tls_available` は `https` connection の後続 call が verified
  TLS transport を使うという静的 capability であり、server との
  handshake 成功を意味しない。credential key や secret を
  authority・返却値の描写に出さない。
- Example: `webdav_provider_info_reports_scheme_and_auth`
  （HTTP/HTTPS の scheme、explicit port を持つ authority、
  root_path、credential configured、no connect/no handshake、
  credential key 非露出を固定）。

## Feature: Import 接続・capability

- Rule: strong pin→`import_verified`→SHA-256 blob→
  offline 再読。capability は正直に宣言
  （search=Unsupported、checksum_hint=Unsupported、
  pin=ConditionalStrong、access=ReadOnly）。
- Example: `import_verified_consumes_webdav_pin`、
  `capabilities_declared`、`search_is_typed_unsupported`。

## Feature: 実 WebDAV からのオフライン再生

- Rule: `bash docker/verify.sh` で Apache `mod_dav` の TLS・Basic 認証を
  通して `verified-playback.wav` を選択する。strong ETag の `IfMatch`
  pin を `import_verified_pinned` に渡し、公開済み WAV の PCM デコード、
  `Verified` への遷移、プロジェクト保存を確認する。
- Example: 稼働中の `webdav` コンテナがなくなってから、認証情報なしで
  バンドルと SHA-256 blob を読み直す。`HeadlessDriver` の 2 ch ×
  1,536 フレーム全体が、予定したクリップ範囲の PCM と範囲外の無音に
  一致すること。curl の 412、誤 credential の `AuthExpired`、
  foreign CA の `TlsVerification` も確認する。Windows Credential Manager
  の throwaway entry について、active は production resolver 経由の
  browse/pin/verified-import、missing は `CredentialMissing`、revoked は
  `AuthExpired`、誤 credential は server 401 由来の `AuthExpired` を確認し、
  probe 出力に credential material がないことと cleanup を確認する。
  weak/missing ETag の拒否は既存の in-process fixture が検証する。
- Evidence: `evidence/sv90/verification.md`。実 GUI、macOS/Linux
  credential backend、Cross OS、実録音/再生の非阻害はこの lane の対象外。

## Feature: 非回帰

- Rule: 既存 ALIB-01/02/03/04 test が全て pass。
  AudioLens/RT/Golden に影響しない。
- Example: `mise run test`/`test-rt`/`test-msrv` 全 pass、
  `tests/contract.rs`/`cache.rs`/`import.rs`/`local.rs`/
  `project.rs`/`git.rs`/`types.rs`/`containment_swap.rs`
  非退行。
