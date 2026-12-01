---
id: "DES-VCSW02LocalCommit756"
type: "design"
status: "active"
title: "VCS-W02 固定 index と ref 公開境界"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-w02-commit.md"]
---

# VCS-W02 固定 index と ref 公開境界

Project の `VcsWriteProvider` に `commit` を加える。未実装 provider の既定値は `Unsupported` とし、`VcsReadProvider` と `apply_stage` の契約は変えない。Library の Git adapter は detection 時の worktree と Git directory を使用する。Git CLI は `show-ref --exists` と `hook run --ignore-missing` を備えるものを前提とする。

1. intent を検証し、承認した tree、parent、identity、本文から commit の候補 OID を算出する。`hash-object` はこの段階では object を書かない。
2. HEAD を照合する。候補が既に HEAD にある場合は receipt の再送か `UnknownOutcome` に分岐する。新規の書込みでは `index.lock` を排他的に取得し、Git directory 内の一時 index に入力を複製する。既存 `index.lock` は上書きしない。
3. 一時 index の scoped `ls-files --stage -z` を W01 と同じ形式で fingerprint 化し、`write-tree` の whole-index OID と合わせて検証する。通常 commit のみを受け付け、merge や sequencer 進行中は拒否する。
4. Git の hook 検索規則で `pre-commit`、`prepare-commit-msg`、`commit-msg` の順に実行する。hook には一時 index と一時メッセージを渡す。hook の変更で承認済み入力が変われば拒否し、変更を live index へ反映しない。
5. 承認済みのバイト列を一度だけ commit object として書く。現在の symbolic HEAD を再確認し、指定ブランチを `update-ref --no-deref <ref> <new> <old>` で更新する。CAS 失敗後は ref を観測して競合と不確定を区別する。その時点で未参照の object が残り得る。別ブランチへの同時 checkout があっても CAS の書込み先は切り替わらない。symbolic HEAD の確認とブランチ CAS 自体を一つの不可分操作とはみなさない。
6. 公開を確認してから `post-commit` を実行する。公開後に失敗しても ref を戻さず、その失敗と公開 OID の両方を返す。`reference-transaction` hook は Git が呼び出す。その hook などで `update-ref` が失敗し、競合とも断定できない場合は `UnknownOutcome` とする。

取消は副作用境界で協調的に確認する。CAS を起動する前までは `Cancelled`、公開操作中の取消は結果を `UnknownOutcome` とする。実行中の Git や hook を kill しない。hook は sandbox ではなく、明示的な ref 更新や worktree の直接編集など、任意の hook 自身の副作用は adapter の非変更保証に含めない。

同じ commit bytes から再計算した OID が現在の HEAD にある場合だけ回復とみなし、adapter 内の直近 receipt を照合する。永続ジャーナルは導入しないため、強制終了時の一時ファイルや index lock の回収、再起動をまたぐ hook の状態確定や通知の一回性は後続課題とする。Git CLI を直接使う現段階では Synvelis の固有契約と一体であり、他 Consumer の要件が確認されるまで共通基盤へ移さない。
