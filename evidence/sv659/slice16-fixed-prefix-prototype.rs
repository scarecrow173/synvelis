        macro_rules! check_prefix {
            ($len:literal) => {{
                let again = replay(&bytes[..$len]);
                assert!(again.stop == StopReason::CleanEnd);
                assert!(again.records == out.records);
            }};
        }
        match out.prefix_len {
            0 => check_prefix!(0),
            1 => check_prefix!(1),
            2 => check_prefix!(2),
            3 => check_prefix!(3),
            4 => check_prefix!(4),
            5 => check_prefix!(5),
            6 => check_prefix!(6),
            7 => check_prefix!(7),
            8 => check_prefix!(8),
            9 => check_prefix!(9),
            10 => check_prefix!(10),
            11 => check_prefix!(11),
            12 => check_prefix!(12),
            13 => check_prefix!(13),
            14 => check_prefix!(14),
            15 => check_prefix!(15),
            16 => check_prefix!(16),
            17 => check_prefix!(17),
            18 => check_prefix!(18),
            19 => check_prefix!(19),
            20 => check_prefix!(20),
            21 => check_prefix!(21),
            22 => check_prefix!(22),
            23 => check_prefix!(23),
            24 => check_prefix!(24),
            25 => check_prefix!(25),
            26 => check_prefix!(26),
            27 => check_prefix!(27),
            28 => check_prefix!(28),
            29 => check_prefix!(29),
            30 => check_prefix!(30),
            31 => check_prefix!(31),
            32 => check_prefix!(32),
            33 => check_prefix!(33),
            34 => check_prefix!(34),
            35 => check_prefix!(35),
            36 => check_prefix!(36),
            37 => check_prefix!(37),
            38 => check_prefix!(38),
            39 => check_prefix!(39),
            40 => check_prefix!(40),
            41 => check_prefix!(41),
            42 => check_prefix!(42),
            43 => check_prefix!(43),
            44 => check_prefix!(44),
            _ => unreachable!(),
        }
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_probe_fixed_prefix44_bounded() {
        let bytes: [u8; 44] = kani::any();
        assert_replay_contract(&bytes);
    }
