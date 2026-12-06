# stale S1 lane artifact の disposition

## 結論

`evidence/sv127/lane-logs/` は round-2 の S2 evidence に採用しない。これらは sv127-tim03-s1 worktree で採取された既存 artifact であり、多くの log が `G:/orca/workspaces/synvelis/sv127-tim03-s1` を埋め込んでいる。round-2 で必要な `test-tim03-dynamic-musical-transport` の log も欠けている。したがって、この directory は read-only の inventory 対象にとどめ、S2 lane ledger や PR verification の現行証拠へコピーしない。

## 採用しない理由

1. 取得対象が round-2 の最終 measurement HEAD `df38545fbd1755dbb6cc64810aa492a338d78a7f` と一致しない。round-2 は post-merge measurement surface で lane を再実行し、SHA chain を示す必要がある。
2. log に残る path が S1 worktree を指し、実行環境の同一性を S2 worktreeの証拠として示せない。
3. round-2 の必須 27 lane のうち lane 22 `mise run test-tim03-dynamic-musical-transport` に対応する log がない。
4. lane 25/26 は S1/S2 artifact JSONL を現在 HEADで再採する必要があり、stale log の転用では separator disposition と artifact semantic verdict を分けられない。

## inventory

| artifact | exit | log bytes | S1 worktree path embedded | disposition |
| --- | ---: | ---: | --- | --- |
| check-headless-deps | 0 | 124 | no | stale。参照のみ |
| check-ruviform-rev | 0 | 178 | no | stale。参照のみ |
| check-synvelis-app | 0 | 418 | yes | stale。参照のみ |
| check-synvelis-player | 0 | 445 | yes | stale。参照のみ |
| fmt-check | 1 | 899 | no | stale。参照のみ |
| fmt-check-mirror | 0 | 41 | no | stale。参照のみ |
| fmt-package-check | 0 | 0 | no | stale。参照のみ |
| fmt-scoped-check | 0 | 0 | no | stale。参照のみ |
| lint-actions | 0 | 28 | no | stale。参照のみ |
| lint-synvelis-app | 0 | 105 | no | stale。参照のみ |
| lint-synvelis-player | 0 | 425 | yes | stale。参照のみ |
| prek-all-files-final | 0 | 720 | no | stale。参照のみ |
| test-msrv | 0 | 351052 | yes | stale。参照のみ |
| test-pc-c4-l1 | 0 | 60400 | yes | stale。参照のみ |
| test-rt | 0 | 100425 | yes | stale。参照のみ |
| test-synvelis-app | 0 | 60518 | yes | stale。参照のみ |
| test-synvelis-player | 0 | 47276 | yes | stale。参照のみ |
| test-tim03-automation-frame-matrix | 0 | 130512 | yes | stale。参照のみ |
| test-tim03-capability-matrix | 0 | 60631 | yes | stale。参照のみ |
| test-tim03-fault-isolation | 0 | 111271 | yes | stale。参照のみ |
| test-tim03-frame-boundary-matrix | 0 | 87646 | yes | stale。参照のみ |
| test-tim03-instrument-transport | 0 | 26384 | yes | stale。参照のみ |
| test-tim03-l1 | 0 | 4439 | yes | stale。参照のみ |
| test-tim03-loop-automation-coexistence | 0 | 192054 | yes | stale。参照のみ |
| test-tim03-production-transport | 0 | 47255 | yes | stale。参照のみ |
| test-tim03-s1-clap | 0 | 950 | yes | stale。参照のみ |
| test-tim03-s1-vst3 | 0 | 1334 | yes | stale。参照のみ |
| test-tim03-stateful-boundary | 0 | 121970 | yes | stale。参照のみ |
| test-tim03-transport | 0 | 18107 | yes | stale。参照のみ |

`test-tim03-dynamic-musical-transport` に対応する `.exit`/`.log` は存在しない。S1 non-regression laneを round-2 で再実行した結果は、S2 evidence の `lane-logs/lane25-*` と lane ledger に新規実行として記録する。
