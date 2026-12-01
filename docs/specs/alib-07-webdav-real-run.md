---
id: "SPEC-alib07-webdav-real-run"
type: "spec"
status: "implemented"
title: "ALIB-07 — WebDAV 実 provider（docker/compose）による fault matrix 実走手順（synvelis#633）"
created: "2026-11-25"
updated: "2026-11-25"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/633"
    - "https://github.com/scarecrow173/synvelis/issues/91"
  changes:
    added:
      - type: "file"
        path: "docs/specs/alib-07-webdav-real-run.md"
      - type: "file"
        path: "docker/verify.sh"
      - type: "file"
        path: "docker/webdav-probe/src/main.rs"
---

# WebDAV 実 provider による fault matrix 実走手順

## 対象と位置づけ

`docs/test-specs/alib-07-fault-matrix.md` の WebDAV 経路で「実 WebDAV server は NotRun」と注記された行を、docker で立ち上げた実 Apache `mod_dav` サーバへ実 `WebDavProvider` を通して実走するための手順を定める。本書は環境と手順の提供であり、matrix 本体（`docs/test-specs/`）の verdict 更新は後続 gate slice が行う。実走で使う構成の選定根拠は `docs/designs/alib-07-webdav-docker-provider.md`、実測記録は `evidence/sv633/` にある。

## 対象 Case

| matrix 行 | 実サーバで検証できる部分 |
| --- | --- |
| LIB-PIN-03（WebDAV If-Match strong/weak） | strong ETag の pin・`If-Match` conditional GET・curl で 412。weak/missing ETag と 412 の型付きエラーは in-process fixture で確認する |
| LIB-PIN-05（auth revoke / permission denied）のうちサーバ起因の部分 | 401→`AuthExpired`（誤 credential）・403 系（権限設定を変えた場合） |
| browse/stat/preview 系の行（scripted mock を実サーバへ置き換える確認） | `coverage=Complete` の browse・`byte_len` の stat・Range preview |

## 前提

- Docker Desktop（docker compose v2 以降）が動作すること。
- 初回のみ `cp docker/.env.example docker/.env` して `WEBDAV_USER` / `WEBDAV_PASSWORD` を設定する。ポートを変える場合は `WEBDAV_PORT` も設定する。
- リポジトリルートをカレントにして実行する（probe は `WEBDAV_CA` の相対パスをカレントから解決する）。
- `mise exec -- cargo` が使えること（probe は独立 workspace の `Cargo.lock` を使う）。
- Git LFS の `verified-playback.wav` が展開済みであること。未取得なら `mise exec -- git lfs pull` を実行する。
- 同じ Compose プロジェクトを使う別の検証を同時に実行しないこと。

## 手順

### 一括 lane

```sh
bash docker/verify.sh
```

`config -q` → `up -d --build` → `sample.txt` の curl 契約確認
→ online import と保存 → `stop webdav` と停止確認 → offline 再生
→ `down` を順に実行する。Docker が使えない環境は `verdict=NotRun`（exit 0）、
`.env` 未作成は `verdict=SETUP`（exit 2）。検証失敗は exit 1 とし、
全確認と `down` が成功した場合にだけ `verdict=PASS` を出す。
一括実行では、停止する Compose サーバと接続先を一致させるため、
オンライン側の URL を `https://localhost:${WEBDAV_PORT:-8443}` に固定する。

### 個別操作

```sh
compose=(docker compose -f docker-compose.webdav.yml --env-file docker/.env)
probe=(mise exec -- cargo run --locked --manifest-path docker/webdav-probe/Cargo.toml)
mkdir -p docker/.verify-tmp
scratch=$(mktemp -d docker/.verify-tmp/webdav.XXXXXX)
"${compose[@]}" up -d --build
# サーバの起動を確認してから取り込む。WEBDAV_PORT を変えた場合は URL に反映する。
(
  set -a; . docker/.env; set +a
  WEBDAV_URL="https://localhost:${WEBDAV_PORT:-8443}" "${probe[@]}" -- online "$scratch"
)
"${compose[@]}" stop webdav
"${compose[@]}" ps --status running --quiet webdav
# 上の停止が成功し、稼働中の webdav コンテナが 0 件の場合にだけ再生する。
env -u WEBDAV_USER -u WEBDAV_PASSWORD -u WEBDAV_URL -u WEBDAV_ROOT \
  -u WEBDAV_CA -u WEBDAV_FOREIGN_CA "${probe[@]}" --offline -- offline "$scratch"
"${compose[@]}" down
```

online は browse で `verified-playback.wav` を名前で選び、stat と
strong ETag の pin（`ConditionalStrong` / `StrongValidator` / `IfMatch`）
を確認する。ライブラリの Verified Import で条件付き GET を行い、公開済み
blob の PCM デコードを検証し、ソースを `Verified` に進めて保存する。
Range preview、誤 credential（`AuthExpired`）、foreign CA
（`TlsVerification`）まで成功すると `PROBE ONLINE PASS` を出す。

offline はプロバイダーを構築せず、認証情報も読まない。保存済みバンドルと
公開済み blob からソースを解決し、`HeadlessDriver` の 6 ブロック全体
（2 ch × 1,536 フレーム）を照合する。出力 `[64,764)` は素材の
`[13,713)`、それ以外は無音である。完全一致で `PROBE OFFLINE PASS` を
出す。一括実行では終了時に今回の一時ディレクトリを削除する。
個別実行では `down` 後、作成した一時ディレクトリを削除する。

### verdict の記録方法

再生検証のコマンド・exit code・観測は `evidence/sv90/verification.md` に
記録する。未実施の軸は `NotRun` と理由を残し、fault matrix の verdict は
後続の受入作業で更新する。

## 接続設定の正本

| 項目 | 値 / 置き場所 |
| --- | --- |
| endpoint | `https://localhost:${WEBDAV_PORT}`（既定 8443） |
| `root_path` | `/library`（`WEBDAV_ROOT` で変更可。fixture は `docker/webdav/data/library/`） |
| trust 用 CA | `docker/webdav/certs/ca.crt`（certgen が生成。`TlsTrust::from_pem` の入力） |
| 認証 | `docker/.env` の `WEBDAV_USER`/`WEBDAV_PASSWORD` → `Authorization: Basic <base64(user:pass)>` を `OpaqueCredential` として `CredentialResolver` が返す |
| TLS negative 材料 | `docker/webdav/certs/ca-foreign.crt`（無関係な CA。`WEBDAV_FOREIGN_CA`） |

## 制約と既知事項

- 現行の `docker/webdav/conf/webdav.conf` に `DirectorySlash Off` は
  ない。既定の `mod_dir` は `/library` への PROPFIND を `/library/` に
  301 リダイレクトする。末尾の `/` を落としてリダイレクトを繰り返す
  provider の不具合は synvelis の `#634` で修正済みであり、
  `evidence/sv634/` に修正前後の記録がある。curl も `-L` で追従する。
- 現構成では PUT/DELETE/LOCK・weak/missing ETag・権限別 403 を検証
  しない。実サーバの実走記録では `NotRun` とする。
- Windows 版 curl（schannel）は私有 CA の revocation check で失敗するため、スクリプト内の curl は全て `--ssl-no-revoke` 付きである（他プラットフォームでは無害）。
- 生成物（`docker/webdav/certs/`・`docker/.env`・`docker/.verify-tmp/`・
  probe の `target/`）は gitignore 済みであり、認証情報や秘密鍵はコミットしない。
