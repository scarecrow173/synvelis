use super::*;
use crate::monitor_rt::{
    MonitorRtNodeConfig,
    output::{MonitorAuditionBasis, prepare_monitor_output},
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};

#[test]
fn revoking_either_permit_after_graph_copy_clears_output_and_receipt() {
    for revoke in [None, Some(0), Some(1)] {
        let (mut owner, mut callback) = prepare_monitor_output(MonitorRtNodeConfig {
            format: AudioFormat {
                sample_rate: SampleRate::new(48_000).unwrap(),
                layout: ChannelLayout::Stereo,
                sample_format: SampleFormat::F32,
            },
            max_block_frames: 16,
            ramp_frames: 0,
            control_capacity: 4,
        })
        .unwrap();
        let status = Arc::clone(owner.schedule().status());
        let mut basis = [
            Some(MonitorAuditionBasis::default()),
            Some(MonitorAuditionBasis::default()),
        ];
        let guards = basis.each_ref().map(|b| b.as_ref().unwrap().permit());
        let block = owner
            .queue_guarded_audition_block(0, [Box::new([0.25; 16]), Box::new([-0.125; 16])], guards)
            .unwrap();
        assert_eq!(block.receipt(), None);
        let mut left = [1.0_f32; 16];
        let mut right = [1.0_f32; 16];
        let result =
            callback.process_audition_at_copy(&block, &mut [&mut left, &mut right], || {
                assert_eq!(status.applied_blocks(), 1);
                assert_eq!(status.output_frames(), 16);
                assert_eq!(status.last_applied_sequence(), 0);
                if let Some(index) = revoke {
                    drop(basis[index].take());
                }
            });
        if revoke.is_some() {
            assert!(matches!(result, Err(MonitorAuditionError::Expired)));
            assert_eq!(block.receipt(), None);
            assert_eq!(left.map(f32::to_bits), [0; 16]);
            assert_eq!(right.map(f32::to_bits), [0; 16]);
        } else {
            let committed = MonitorAuditionReceipt {
                sequence: 0,
                frames: 16,
            };
            assert_eq!(result.unwrap(), committed);
            assert_eq!(block.receipt(), Some(committed));
            assert_eq!(left.map(f32::to_bits), [0.25_f32.to_bits(); 16]);
            assert_eq!(right.map(f32::to_bits), [(-0.125_f32).to_bits(); 16]);
            drop(basis[0].take());
            assert_eq!(block.receipt(), Some(committed));
            assert!(matches!(
                callback.process_audition(&block, &mut [&mut left, &mut right]),
                Err(MonitorAuditionError::Expired)
            ));
            assert_eq!(left.map(f32::to_bits), [0; 16]);
            assert_eq!(right.map(f32::to_bits), [0; 16]);
        }
    }
}
