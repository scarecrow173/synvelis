# TIM-04 undo/redo runtime re-apply evidence

対象: synvelis#128 partial slice。OSはWindows、archはx86_64。本 evidence は実 lane output と `TIM04_UNDO_EVIDENCE` streamから機械生成した。前段 evidenceの写し替えではない。

## Oracle matrix

| oracle | verdict | operation | recreation | restore calls | exact hits | lifecycle/failure evidence |
| --- | --- | --- | --- | ---: | ---: | --- |
| D01 | no_op | undo | no_recreation_observed | 0 | 0 | `enumerate_parameters,activate,start_processing,stop_processing,deactivate,enumerate_parameters,activate,start_processing` / `no_recreation` |
| D02-redo | restored | redo | recreation_observed | 1 | 1 | `activate,start_processing,stop_processing,deactivate,restore_state,enumerate_parameters,activate,start_processing` / `-` |
| D02-undo | restored | undo | recreation_observed | 1 | 1 | `activate,start_processing,stop_processing,deactivate,restore_state,enumerate_parameters,activate,start_processing` / `-` |
| D04 | failed | undo | recreation_observed | 0 | 0 | `stop_processing,deactivate,enumerate_parameters,activate,start_processing,enumerate_parameters,activate,start_processing` / `undo_redo_manifest_ambiguous` |
| D05-corrupt | failed | undo | recreation_observed | 0 | 0 | `stop_processing,deactivate,enumerate_parameters,activate,start_processing,enumerate_parameters,activate,start_processing` / `blob_corrupt` |
| D05-missing | failed | undo | recreation_observed | 0 | 0 | `stop_processing,deactivate,enumerate_parameters,activate,start_processing,enumerate_parameters,activate,start_processing` / `blob_missing` |
| D08 | failed | undo | recreation_observed | 1 | 1 | `enumerate_parameters,activate,start_processing,stop_processing,deactivate,restore_state,enumerate_parameters` / `lifecycle_failed` |

D03 production integrationは Unsupported/NotRunである。現行 production endpoint bindingが project routing bindingを live identityとして渡すため、valid manifest + valid provenance + host-only live binding mismatchを構成できない。unit admission oracle `standard_restore_detects_each_stable_identity_mismatch_before_blob_bytes` は lane11で実走し Passしたが、production D03 Passとは分離する。D01は project metadata content undoで endpoint identity/create count不変を検証した。parameter-only undoについては現行 control-model rebuildが per-generation isolationを起こし得るため、no-recreation assertionには使っていない。

## Canonical lane ledger

| lane | canonical command | execution shape | verdict | exit | start HEAD | end HEAD | summary | raw log SHA-256 | exit SHA-256 |
| --- | --- | --- | --- | ---: | --- | --- | --- | --- | --- |
| lane01 | `mise run fmt-check` | dispatch=InfrastructureFailure(os error 206); exact-commit mirror=Pass | Pass | 1 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | canonical path: Windows os error 206; exact-commit short-path mirror Pass | `329a4a5c90936bf524fe1f7636aaad866827bcabbfb9ca312c64924eb72ab00c` | `4355a46b19d348dc2f57c046f8ef63d4538ebb936000f3c9ee954a27460dd865` |
| lane02 | `mise run check synvelis-app` | dispatch worktree | Pass | 0 | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | compile finished | `605547bd53c27a2539b9e9577604d7c5efb13a21519ce19a99b949447ea5dd30` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane03 | `mise run lint synvelis-app` | dispatch worktree | Pass | 0 | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | compile finished | `edf4285c7f6b71213832ae4289711ecb6805d7a0b81980b8a8d92010cb08d171` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane04 | `mise run test synvelis-app --lib composition` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 14 passed/0 failed/0 ignored (1 suites) | `aaf3326848e6b1344b48fc1f69413cc04076b77c5951eb36c3578e4db1a4e376` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane05 | `mise run test synvelis-app --test tim04_undo_runtime_reapply -- -- --test-threads=1 --nocapture` | dispatch worktree | Pass | 0 | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | 7 passed/0 failed/0 ignored (1 suites) | `bf8d3f05dc659c7de18d545fc6f507197adc65bb575c2a1a7b2d802db6362040` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane06 | `mise run test synvelis-app --test tim04_restore_at_attach -- -- --test-threads=1 --nocapture` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 15 passed/0 failed/0 ignored (1 suites) | `c790a07b26955c47b1d73de8674e63d6a97c1c09690bb4bf7c861c5c2f7af1a3` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane07 | `mise run test synvelis-app --test tim04_project_switch_reattach` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 8 passed/0 failed/0 ignored (1 suites) | `72fceda9417ad013207b9bb2396a2c0ed3c003cddc2249e7374e8893c0352646` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane08 | `mise run test synvelis-app` | dispatch worktree | Pass | 0 | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | 611 passed/0 failed/53 ignored (92 suites) | `001e2aceb83cc6aefcac50506f52174e571ff04d58897f8fc0455f8edb5898ba` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane09 | `mise run check synvelis-project` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | compile finished | `454a5449c709f5a9296c8b5742eb75e315187329a1c6b60eae2be23acf462f2d` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane10 | `mise run lint synvelis-project` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | compile finished | `aa6414323a7b92c69cff912a5898c16fe1a953e348f346b3fab5c21af0be009a` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane11 | `mise run test synvelis-project --test plugin_state -- -- --test-threads=1 --nocapture` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 47 passed/0 failed/0 ignored (1 suites) | `7c7d46257722e577bf6dd190cdb7de0199036758b3a04db2b6e7d8d3ac0e2f6d` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane12 | `mise run test synvelis-project --test tim04_undo_history_provenance -- -- --test-threads=1 --nocapture` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 8 passed/0 failed/0 ignored (1 suites) | `e38b3177ced9f6a725b9a5308557de788ed1fb6865fa62db76593bfe07841cfa` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane13 | `mise run test synvelis-project --test tim04_restore_at_attach` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 5 passed/0 failed/0 ignored (1 suites) | `4e2617e62e7160d1d7d95b928c6a2624b6ec6611526e50549f30b4e82343efdf` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane14 | `mise run test synvelis-project` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 801 passed/0 failed/3 ignored (73 suites) | `65da87f719c1ed4d614d0c805c972069affce2178964c2d0c5e75de0ee67adf9` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane15 | `mise run check synvelis-workspace` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | compile finished | `e2ec7ce6b4f09083484ac4e91eab41f86f1ddf7b6d61e491d64ae0ac0e525e25` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane16 | `mise run lint synvelis-workspace` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | compile finished | `7d4068c97f968a939e3d7d02a5fa09aefc2cb44288914bb89bea507f27de9a68` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane17 | `mise run test synvelis-workspace` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | 548 passed/0 failed/1 ignored (46 suites) | `6a2f48495eca8114804bbe7cbbd83b46ecea01e6a4c2a94235a6a8136e351cf0` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane18 | `mise run test-rt` | dispatch worktree | Pass | 0 | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | `a6e1c6fba723de262fb93148a62668146cd7f3eb` | 197 passed/0 failed/14 ignored (404 suites) | `97d2231f227088cd0ec3df8200529d1152f5b883d60162b33200cf322b6bc433` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |
| lane19 | `mise run check-headless-deps` | dispatch worktree | Pass | 0 | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | `33f9c670fde10480cdfa8713c0d5cf3882144ea2` | check-headless-deps: no GUI framework deps in 12 headless crates | `43300f4b506fd23f3bcc0bd5b6f209345d7950b600b524d4e820a6fc97a9b05c` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |

`-- -- --test-threads` は mise `raw_args` が最初の separatorを消費する実測挙動への canonical task内 execution shapeである。raw output先頭行は cargoへ `-- --test-threads=1 --nocapture` が届いたことを示す。direct cargoを canonical evidenceへ使っていない。

## fmt mirror

dispatch worktreeの `mise run fmt-check` は Windows `os error 206` で cargo fmt自身が起動できず InfrastructureFailureだった。`G:/sv128tim04undofmt` に exact-commit mirrorを作成し、両treeの HEAD `aec2e10131861f4b280275a496e9f15f36d951a6` 系から最終測定 HEAD `a6e1c6fba723de262fb93148a62668146cd7f3eb`、最終mirrorでは `git ls-files -s | sha256sum` がともに `f6b755960acf779284eaa0101cfcd929ac3053d11f1556c85e07df5df74d82f5`、tracked diff bytesがともに0であることを確認して `mise run fmt-check` exit 0を得た。mirrorは独自変更なし（status bytes 0）を確認して remove済みであり、pathは存在しない。

## Machine audit

ledger verdict、exit integer、raw artifact digest、OS/arch、HEADの機械照合 mismatch count: 0。mismatch: なし。post-hook byte auditは `evidence/sv128/tim04-undo-runtime-reapply-machine-audit.txt` に記録し、hookでbyteが変わった場合は hashを再計算して再照合する。

## Fixed-point SHA chain

lane artifact generation HEADは laneごとの ledger列が正本である。initial main取込後 HEADは `33f9c670fde10480cdfa8713c0d5cf3882144ea2`、test observability instrumentationとlint修正を経て app/workspace影響 laneの measurement HEADは `a6e1c6fba723de262fb93148a62668146cd7f3eb` である。`git diff --name-only 33f9c670fde10480cdfa8713c0d5cf3882144ea2..a6e1c6fba723de262fb93148a62668146cd7f3eb` は `crates/synvelis-app/tests/tim04_undo_runtime_reapply.rs` のみであり、project/workspace crate laneと headless dependency laneへの入力差分はない。app all-target laneと workspace compile laneは再実行した。evidence/docs-only commitを経て final HEADへ進むが、final HEADで全laneを実行したとは記録しない。final HEADは本 evidenceを含む commit自体であり自己参照固定点を偽造しない。PR本文へ実SHAを記録し、evidence/docs-only commitが measurement surfaceを変えないことは `git diff --name-only a6e1c6fba723de262fb93148a62668146cd7f3eb..<final-head>` で検証できる。

## Raw artifact保全

raw artifactは `evidence/sv128/verification-logs/tim04-undo-runtime-reapply/` の `.log.txt`、`.exit`、`.meta`である。`.log`拡張子を使わず、ignore rule変更や強行追加はしていない。timeout/inconclusiveはなく、未実行行もない。
