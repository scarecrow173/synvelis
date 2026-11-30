# rf#1089 read-only fixture impact — ruviform `f4d1334e`

- 記録日: 2026-11-30
- target ruviform SHA: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- 対象 upstream commit: `9931eb79` test(plugin): VST3/CLAP test_gain に read-only parameter fixture を追加 (Refs #1089) (#1095)
- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）

## upstream fixture surface

rf#1089 以降、VST3/CLAP `test_gain` の production-enumerated surface は 2 parameters である。

| parameter | id | flags | range/default |
| --- | ---: | --- | --- |
| `Gain` | 0 | `AUTOMATABLE`、not `READONLY` | `[0.0, 2.0]` / `1.0` |
| `ReadOnlyMeter` | 1 | `READONLY`、not `AUTOMATABLE` | `[0.0, 1.0]` / `1.0` |

upstream host-path tests は CLAP/VST3 ともに `params.len() == 2` を oracle とし、CLAP params count は従来の 1 から 2 へ変わった。`ReadOnlyMeter` への host write は capability-rejected、fixture は rogue direct event を consume せず、writable Gain positive control は維持される、という upstream contract が追加された。

## Synvelis consumer surface

Synvelis の composition root は、pinned host が attached instance の parameter enumeration を公開しないため、factory/route 登録時に static `ParamInfo` catalog を明示する設計である（`crates/synvelis-app/src/composition.rs`、`crates/synvelis-player/src/host.rs`）。現行の test catalog は `Gain` id 0 のみを登録する。

この slice は dependency pin 追従であり、static catalog authority の再設計や readonly typed reject の製品証拠化を行わない。これらは sv#101/#122 の責務に残す。

## 既存 PC-C4 typed-reject evidence への影響

`crates/synvelis-app/tests/pc_c4_l1_typed_rejects.rs` には、rf#1089 前の fixture surface を前提にした記録が残る。

1. readonly capability case は `test_gain exposes only AUTOMATABLE Gain and no read-only parameter` を理由に `Unsupported` と記録する。
2. `target_missing` は param id 1 を missing parameter として使う。
3. unsupported boundary は `test_gain exposes no read-only parameter` と記録する。

pin 後は、これらを upstream fixture surface の記述として読むことはできない。id 1 には `ReadOnlyMeter` が存在し、fixture は read-only capability を公開する。ただし Synvelis の production composition は static catalog に `Gain` のみを登録し、pinned host 経由の real enumeration を使わないため、現行 lane の実行意味は「real fixture surface の自動列挙」ではなく「consumer が明示した static catalog に対する typed reject」に限定される。

したがって、PC-C4 lane が pass しても readonly typed reject の real-fixture 製品証拠が成立した意味ではない。逆に lane が fail した場合は、rf#1089 の fixture surface 変更と static catalog 前提のズレを pin 起因の consumer-visible impact として切り分ける。正しい後続分類は次のとおりである。

- fixture capability: upstream `test_gain` は read-only parameter を公開する。
- consumer catalog authority: Synvelis static catalog は `Gain` のみ。host enumeration 不在のため、fixture capability は production typed-reject surface へ自動接続されない。
- readonly typed reject real-fixture evidence: 未成立。sv#101/#122 で catalog authority / enumeration / target oracle を扱う。
- dynamic post-attach parameter removal/re-enumeration: 未成立。rf#1090 は vocabulary/contract の追加であり、consumer implementation ではない。

## 観測した lane 影響

- `mise run test-tim04-real-abi`: exit 0。TIM-04 state/permission matrix は `test_fault`/`test_stateful` 系 artifact であり、rf#1089 の `test_gain` surface 変更による failure は観測されなかった。
- `mise run test-tim04-l1`: exit 0。runner/fixture が同一 locked graph の wire v12 で動作し、protocol mismatch は観測されなかった。
- `mise run test-tim03-l1`: exit 0。production L1 process oracle は従来どおり `test_gain` id 0 の positive path を使用し、compile/runtime failure は観測されなかった。
- `mise run test-pc-c4-l1`: exit 0。real ABI binding / typed rejects / RT contract の 3 suite がそれぞれ 2 passed / 0 failed。pass は現行 static catalog に対する非回帰であり、readonly real-fixture typed reject の成立証拠には読み替えない。

## 採否

この slice では `ReadOnlyMeter` を static catalog へ追加しない。追加すると `target_missing` の意味、readonly typed reject case、capability generation oracle、PC-C4/sv#101/#122 の受入証拠が同時に変わるためであり、pin 追従 slice の責務を超える。upstream fixture capability の存在と、現行 consumer evidence の限定意味は本ファイルで固定する。
