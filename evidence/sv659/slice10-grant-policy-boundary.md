# Slice 10: GrantPolicy の局所判定境界

開始 base: `87c30d8fab4dbcb927c26e299bf0abdd5762b226`（fetch 後の `origin/main`）。`git merge-base --is-ancestor afe8388d origin/main` は exit 0。設計 §7.3 の単位 (2) と Authorization matrix の GP-P01/P02/P03/P12 を対象とする。

| Property | 有限入力と独立 oracle | 公開入口への接続 |
| --- | --- | --- |
| GP-P01 | 取得済みの task/permit は principal 3 関係（同値、別 ID、同 ID の別 kind）× project 2 × revoked 2 × expiry 4。取得済み grant は principal 3 × project 2 × binding 5（task/session 各一致・不一致、persistent）。どちらも実型の値比較と継続側を検査する。 | descriptor 一致の adapter 由来 agent を使用。`decide` の全 8 stage と `evaluate_commit` で、13 既存欠陥、permit principal/project 不一致、参照先 task 不在の全 16 を検査する。`no applicable authorization`、消費呼出し 0、存在する grant の消費差 0 を要求する。 |
| GP-P02/P03 | caller 2 種 × ID 一致/不一致 × version 一致/不一致。fixture の真理値表は不一致なら descriptor 拒否、一致した human は Permit、一致した agent は次段。 | 全 8 stage × effects なし/空/unsupported を公開 `decide` / `evaluate_effects` で組み合わせ、`evaluate_commit` も確認する。stage/effects は prefix の入力ではない。 |
| GP-P12 | revoked の真偽 × expiry/epoch 各 4 関係（無制限、境界直下、等しい、直上）× 2 atom の capability/permission/data-access 集合。capability は要求版または同 ID の異版を持つ有限 iterator 射影の全 4 subset、permissions と data-access は要求側と付与側を独立に選ぶ。契約 literal の優先順位表と fixture の bit mask から最初の拒否理由を得る。 | `decide` / `evaluate_commit` の独立 reason と非消費。capability の実 `BTreeSet` shell は 4 行の接続 test、単一欠陥の既存 PT を維持し、局所 proof は同時欠陥の優先順位も確認する。 |

production shell は descriptor gate、binding、grant 次元、target、effects、stage の順を維持する。`authorize_agent` は ContextAuthorizer と共有したまま、task/permit/grant の lookup を従来順で行い、取得済みの値を借用して各局所判定に渡す。task/permit は同一の時刻、grant 次元は別の時刻を使う。epoch は revoked/expired でなく ceiling があるときだけ取得する。消費時と消費失敗理由の再取得には手を入れない。文字列は公開 `Deny` を生成するときに所有化する。

初回の `unbound_agent_uniform_no_auth_bounded` と、それを最初に失敗する lookup で分割した task/permit/grant の 6/4/6 shard はいずれも外部監視で停止した。Coordinator の決定により、採用境界を `task_permit_activation_bounded` と `grant_binding_bounded` の借用判定、および公開 PT による接続へ切り替えた。**lookup の合成全体、存在秘匿の公開 reason、全 stage の非消費は Kani では証明していない。** PT は全 16 欠陥を維持する。別々に確保した同値 `Principal` と `TaskRef` を局所 proof に渡す。

`descriptor_gate_bounded` と `grant_dimension_denial_bounded` は名前・入力域を維持する。permissions/data-access の候補はシンボリック selector を挿入ループに渡さず、全 4 個の具体的 `BTreeSet` を作ってから選択する。capability は `BTreeSet` 構築・iterator 完走を proof の外に置き、production の `grant_allows_capability` が呼ぶ typed membership core `capability_ref_membership` を有限 iterator 射影で検証する。射影は同一 ID の要求版・異版の全 4 subset を保持し、実 `CapabilityRef` 値等価を使う。実 `BTreeSet` shell との接続は 4 行の deterministic test が検査する。この変更で permissions/data-access の要求・付与側各 4 subset と ordering の 256 入力は削らない。入力は有限 selector または具体行から構成し、`kani::assume` を使わない。各 proof は拒否と成功側を個別に cover し、descriptor では human Permit と agent 継続を区別する。Kani は lookup の fixture と局所結果まで、公開 reason/消費/全 stage/effects の配線は PT が検証する。

GP-P12 は typed set を事前に構築して選択する段階では、code head `e2978e1b` で shell 361 秒・exit 124、runner 357.237 秒・観測 exit 143 で停止した。これは直接 `BTreeSet` proof の歴史的な resource non-completion であり、assertion 失敗ではない。現行境界は次段落の分離に加え、capability を production shell が呼ぶ typed membership core の有限 iterator 射影へ再構成したものであり、集合述語を未証明 boolean に置換していない。`BTreeSet` 構築・node 探索・iterator 完走は証明対象外として残す。

主変異 `M-GP-DESCRIPTOR-HUMAN-ORDER`: production gate で human を descriptor 照合前に受理する。選択 Kani と `descriptor_mismatch_denies_first` で検出後、同じファイルの hash/diff と再実行で復元を確認する。

予算は 1 harness 当たり Kani Verification Time 300 秒、起動・コンパイル込み外部監視 360 秒。Windows x64 上 Ubuntu WSL2 x86_64 に cargo 1.99.0 / Kani 0.68.0 / CBMC 6.11.0 が導入済み。provisioning 不要。peak memory が取れなければ `unmeasured` とする。結果は別に記録し、timeout・環境不足・zero match を Pass としない。

認可全体、bind/adapter/serde、実 store・oracle・clock の conformance、永続化、並行 revoke、時間等の副チャネル、budget store transition、scope/effects の exact BE、Recovery、K-RJ-01/K-GJ-01、runner 基盤、全件コスト比較および Sync Commit は対象外。設計・matrix・正規入口は `POLICIES.md` §5/§6、設計 §7.3–7.4、slice 8–9 検証仕様と証跡、`mise.toml` / `tools/run-formal-kani.mjs` と照合した。

## GP-P12 の境界分離

旧 harness の 32,768 入力は `2 × 4 × 4 × 4 × 16 × 16` だった。集合 harness は、各射影の型付き集合を構築し、借用して全入力を列挙する。型付き比較を boolean に置き換えない。順序 harness は集合述語の結果を独立に組み合わせる。

| 局所 harness | 入力 | 独立 oracle |
| --- | --- | --- |
| `grant_capability_set_bounded` | 同一 ID の要求版と異版を持つ有限 iterator 射影の全 4 subset | 要求版の bit が存在する。実 `BTreeSet` shell は別 test で接続 |
| `grant_permission_set_bounded` | 2 atom の要求・付与各 4 subset（16 組） | 要求 mask に付与側にない bit がない |
| `grant_data_access_set_bounded` | 2 atom の要求・付与各 4 subset（16 組） | 要求 mask に付与側にない bit がない |
| `grant_dimension_order_bounded` | revoked 2 × 期限 4 × epoch 4 × 述語結果 8（256 組） | 契約順の先頭の reason。epoch 取得と集合述語の短絡も照合 |

`grant_dimension_denial` は同じ production の集合述語を順序判定のクロージャとして渡す。公開 PT は単独欠陥と後続欠陥の重複を `decide(RequestApply)` と `evaluate_commit` に渡す。両方の拒否理由、消費呼出し 0、有限 apply budget の消費差 0 を照合する。

この分離後の局所 verdict は capability/permissions/data-access/ordering とも Pass とする。ただし capability の Pass は有限 iterator 射影を通る membership core のものであり、`BTreeSet` の構築・node 探索・iterator 完走自体の形式証明ではない。実 container shell は deterministic test で接続する。任意の集合・時刻・epoch、公開入口からの合成全体、実 store の変更、並行失効、消費失敗時の再読取は局所 proof の対象外である。[実走証跡](verification.md#gp-p12-集合述語と順序判定) に局所結果と変異検出を記録する。
