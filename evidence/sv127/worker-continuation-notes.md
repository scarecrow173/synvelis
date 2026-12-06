# TIM-03 S1 worker completion note

このファイルは slice 実施中の一時メモを最終状態へ置き換えた記録である。途中の診断用メモは evidence 判定ではない。

最終状態:

- production commands-only scheduled transport seam を実装し、legacy `control_apply_transport` window-head path は wrapper 化せず保持した。
- VST3/CLAP real ABI evidence は各 35 rows。29 rows は Pass、6 rows は Coordinator 判断に従い Unsupported。
- Unsupported rows は tiny-edge positive PCM cells `B=1` / `B=W-1` (`W ∈ {100,128,256}`) に限定される。receipt exactness、exact process lengths、atomic/negative rows、middle rows は Pass のままである。
- measured quantization detail: `B=1` は実効的に window head (`B=0`)、`B=W-1` は次 window head へ量子化される。VST3/CLAP 共通、fresh setup、反復 click で再現する。
- この Unsupported は TIM-03 scheduler/interior exactness 自体の否定ではなく、rf1071 lineage に記録された out-of-process L1 PCM delivery/copy model が tiny-edge positive sub-`max_frames` split を独立 click position として表現できない documented limitation である。
- upstream enhancement candidate: ruviform 側で sub-`max_frames` split positive support を検討する余地がある。Issue 起票は Coordinator が行う。
- 全 rows で `fake_evidence_promoted=false`、`partial_staging_observed=false`、`late_quantization_observed=false`。
