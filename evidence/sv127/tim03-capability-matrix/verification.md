# TIM-03 capability matrix verification note

`mise run test-tim03-capability-matrix` を実行し、24 row を `extract-matrix.mjs` で `matrix.jsonl` へ抽出した。本 slice で `fault-timing` は両 ABI で Pass / `FrameAccurateEvents`、`full-fault-matrix` は両 ABIで Unsupported に更新された。full matrix aggregate を Pass に丸めていない理由は、error status が両 ABI で production surface から観測できず、VST3 bad_time tail も観測できないためである。rt_alloc/invalid/permission_denied/abort/exit/hang/none と CLAP bad_time は dedicated fault isolation lane で実測した。

`fault-timing` の Pass は automation ledger の media frame 640、transport anchor 512、`call_start=1024`、`frame_offset=128`、expected physical frame 1152 の再構成に基づく。nonfatal mode effect は 2-block L1 lookahead 後の block granularity 観測であり、mode effect 自体の frame accuracy は主張しない。instrument/MIDI/note_off、stateful timing、production scan/registry、detach receipt、same-plugin simultaneous ordering、GUI/EXT-L3/3OS/AudioLens cross-consumer、RF#628 oracle 統合は Pass と主張していない。
