    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_probe_single_pass_len44_bounded() {
        let bytes: [u8; 44] = kani::any();
        let out = replay(&bytes);
        assert!(out.prefix_len <= 44);
        assert!((out.stop == StopReason::CleanEnd) == (out.prefix_len == 44));
        for (i, rec) in out.records.iter().enumerate() {
            assert!(rec.seq == i as u64);
        }
    }
