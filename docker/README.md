# docker/ — WebDAV 実 provider 検証環境（synvelis#633）

ローカル/opt-in の検証 lane。CI には組み込まない。
`docs/test-specs/alib-07-fault-matrix.md` の「実 WebDAV server は
NotRun」注記行を実走するための、TLS・Basic 認証付き Apache
httpd + mod_dav サーバを docker compose で立てる。
`verified-playback.wav` を実 WebDAV から取り込み、サーバ停止後に
保存したプロジェクトと公開済み blob だけでサンプル単位の再生結果を照合する。

- 仕様・手順・接続設定: `docs/specs/alib-07-webdav-real-run.md`
- イメージ選定根拠: `docs/designs/alib-07-webdav-docker-provider.md`
- 実測記録: `evidence/sv90/verification.md`（再生）、`evidence/sv633/verification.md`（接続）

## 構成

| パス | 役割 |
| --- | --- |
| `../docker-compose.webdav.yml` | certgen + webdav の 2 service 定義（ルート） |
| `webdav/Dockerfile` | `httpd:2.4.71-alpine` へ ssl/dav module を有効化 |
| `webdav/conf/webdav.conf` | 443 vhost・`Dav On`・Basic 認証・証明書パス |
| `webdav/certgen.sh` | throwaway 私有 CA・サーバ証明書・htpasswd の初回生成 |
| `webdav/certs/` | 生成物の置き場（gitignored — `docker/.gitignore`） |
| `webdav/data/` | 検証用 fixture（`/library` 配下の読み取り専用データ） |
| `webdav-probe/` | 実 `WebDavProvider` で取り込み、停止後の headless 再生を照合する独立 crate |
| `.env.example` | `docker/.env` のテンプレ（実値はコミットしない） |
| `verify.sh` | ruviform rev guard → up → curl 契約 → credential bootstrap/state matrix → online import → stop → offline 再生 → credential cleanup → down |

## 使い方

再生用 WAV は Git LFS で管理する。未取得なら `mise exec -- git lfs pull` を実行する。

```sh
cp docker/.env.example docker/.env   # 初回のみ。値を編集する
bash docker/verify.sh                # 一括実行（推奨）
```

probe は `mise exec -- cargo` で起動する。個別実行と一時ディレクトリの
扱いは [実サーバ検証手順](../docs/specs/alib-07-webdav-real-run.md) を参照。
macOS/Linux では production credential backend が未対応なので lane は
`NotRun` で終了する。plaintext/env fallback は用意しない。

## 接続設定（provider 側）

| 項目 | 値 |
| --- | --- |
| `WebDavUrl` | `https://localhost:<WEBDAV_PORT>`（default 8443） |
| `WebDavConfig.root_path` | `/library` |
| `TlsTrust::from_pem` | `docker/webdav/certs/ca.crt`（生成された私有 CA） |
| `credential_key` | 実行毎に一意な throwaway key。`docker/.env` の user/password は bootstrap 時だけ使い、`synvelis-credential/v1` envelope を Windows Credential Manager へ provision する。online/credential probe プロセスからは `WEBDAV_USER`/`WEBDAV_PASSWORD` を外し、production `AssetCredentialResolver::system()` が解決する |
| foreign CA | `docker/webdav/certs/ca-foreign.crt`（TLS 拒否の確認用） |

証明書・鍵・htpasswd は `docker/webdav/certs/` に生成されるだけで
コミットされない（`docker/.gitignore` + `detect-private-key`）。
作り直すときは `certs/` を空にして `up` し直す。
