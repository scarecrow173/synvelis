---
id: "DES-VCSW03RemoteSync757"
type: "design"
status: "active"
title: "VCS-W03 比較・承認と条件付き ref 更新"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-w03-sync.md"]
  related: ["docs/designs/vcs-w02-commit.md"]
---

# VCS-W03 比較・承認と条件付き ref 更新

## 読み取りと承認

`VcsReadProvider` は変更しない。write port の `preview_sync` で設定済みの fetch URL と push URL を解決し、双方が同じ canonical bare directory を指す場合だけ比較する。source repository とそのディレクトリを opaque binding にまとめ、承認後に照合する。URL、raw path、credential は port の結果に含めない。

読み取りでは `for-each-ref` で宛先を固定し、コミットの祖先を二つの object store で調べる。各 Git リポジトリが自分の tip の祖先を保持するため、`Ahead` の判定は source、`Behind` の判定は remote でできる。shallow repository、legacy graft、宛先の symbolic ref は未対応とし、replace ref と lazy fetch は使わない。比較のために object や tracking ref を書き換える必要はない。

## 送信と照合

承認後、adapter は宛先と現在の ref を読み直し、祖先関係を再計算する。通常の `git push` の事前読み取りだけでは、receiver が別の祖先 OID を広告した場合にその新しい値を起点として送信できるため、承認時の OID を条件にできない。代わりに `receive-pack --stateless-rpc` に一つの `old new ref` コマンドと pack を渡す。`old` に承認時の OID を入れることで、Git の ref transaction がロック下で一致を検証する。receiver でも `receive.denyNonFastForwards=true` を指定し、Git の通常の `pre-receive` / `update` hook を迂回しない。通常の ref transaction を置き換える `receive.procReceiveRefs` は未対応とする。

成功判定には process の正常終了と宛先の `report-status` の両方を要求する。送信後の取消・timeout・応答欠落は更新済みかもしれないため `UnknownOutcome` とする。`SyncRecheck` は read-only で、別の provider インスタンスでも同じ宛先を照合できる。失敗時の巻き戻しや再送はしない。Git が ref を拒否した場合でも、既に受け取った object が remote に残る場合がある。

各呼び出しの Git 実行に 60 秒の期限を設け、pack は 64 MiB までとする。Git と remote 設定・hooks は信頼済みのローカル環境を前提とする。hook 自身や管理操作が任意に ref topology・設定・ディレクトリの実体を変更する場合は保証外とする。通常の競合 writer による直接 branch ref の OID 変更は CAS の検出対象である。

この段階では二つ目の利用先がなく、Git transport を共通基盤へ切り出さない。承認と receipt の契約は Synvelis の write port に残す。
