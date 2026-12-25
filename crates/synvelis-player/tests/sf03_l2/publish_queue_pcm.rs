//! Measure the actual callback after a real bounded publication refusal.
//! Every committed clip slip has a different source offset. Unlike an
//! identical-plan burst, the independent PCM oracle identifies whether
//! the last accepted generation or the newest rejected one actually ran.

use super::*;
use synvelis_player::PlayReport;
use synvelis_player::fixture::fixture_sample_f32;
use synvelis_project::{RoutingActivationState, RoutingSourceMap};

fn assert_offset(report: &PlayReport, offset: usize) {
    let frames = engine().block_frames;
    assert_eq!(report.frames, u64::try_from(frames).unwrap());
    assert_eq!(report.pcm.len(), 2);
    for (channel, plane) in report.pcm.iter().enumerate() {
        assert_eq!(plane.len(), frames);
        assert!(plane.iter().any(|sample| *sample != 0.0));
        for (frame, sample) in plane.iter().enumerate() {
            assert_eq!(
                sample.to_bits(),
                fixture_sample_f32(channel, offset + frame).to_bits(),
                "offset {offset}, ch {channel}, frame {frame}"
            );
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)] // one actual saturated-publication and observation sequence
fn sf03_publish_queue_full_observes_last_accepted_distinct_pcm_not_rejected_revision() {
    let root = scratch("queue-full-distinct-pcm");
    let (mut c, media) = minimal_project(&root);
    let clip = *c.live().clips.keys().next().unwrap();
    let mut eng = new_engine();
    let first = drive(&mut eng, &mut c, &media, 1, 1);
    assert_offset(&first, 0);
    let active = eng.rt_status().active_generation;
    assert_eq!(active, 1);
    assert_eq!(eng.receipt().unwrap().last_good_generation, Some(active));
    eng.stop();
    eng.seek(0);
    eng.collect();
    assert_eq!(eng.cursor(), 0);

    // Legitimate Project slip commits, but no callbacks run through
    // the burst. Keep the precise final successfully published map
    // and the first failing attempt rather than assuming queue size.
    let mut accepted: Option<(usize, RoutingSourceMap)> = None;
    let mut rejected = None;
    for id in 2..200_u64 {
        let offset = usize::try_from(id * 7).unwrap();
        let playback = natural_playback(i64::try_from(offset).unwrap(), 480);
        let revision = apply(
            &mut c,
            ProjectOp::SetClipPlayback {
                clip_id: clip,
                playback,
            },
        );
        let req = request(id, revision);
        let prepared = eng
            .prepare(&req, c.live(), revision, deps_default(c.live(), &media))
            .unwrap()
            .expect_built();
        let map = prepared.source_map.clone();
        match eng.publish(prepared, c.live(), revision) {
            Ok(receipt) => {
                assert_eq!(receipt.published_generation, Some(map.generation));
                assert_eq!(eng.source_map(), Some(&map));
                accepted = Some((offset, map));
            }
            Err(RoutingFault::PublishQueueFull) => {
                rejected = Some((offset, map, req.request_id));
                break;
            }
            Err(other) => panic!("unexpected publication fault: {other:?}"),
        }
        assert_eq!(eng.rt_status().active_generation, active);
        assert_eq!(eng.cursor(), 0);
    }
    let (last_offset, last_map) = accepted.expect("a new plan was successfully queued");
    let (rejected_offset, rejected_map, rejected_id) =
        rejected.expect("bounded publish queue must actually reach its limit");
    assert_ne!(last_offset, rejected_offset);
    assert_ne!(
        last_map.build_key.routing_fingerprint,
        rejected_map.build_key.routing_fingerprint
    );
    assert!(last_map.generation > active);
    assert!(rejected_map.generation > last_map.generation);
    assert_eq!(c.live_revision(), rejected_map.project_revision);
    assert_ne!(c.live_revision(), last_map.project_revision);
    assert_eq!(
        c.live().clips[&clip].playback,
        natural_playback(i64::try_from(rejected_offset).unwrap(), 480)
    );
    assert_eq!(eng.rt_status().active_generation, active);
    assert_eq!(eng.source_map(), Some(&last_map));
    let failure = eng.receipt().unwrap();
    assert_eq!(failure.request_id, Some(rejected_id));
    assert_eq!(failure.build_key.as_ref(), Some(&rejected_map.build_key));
    assert!(matches!(
        failure.state,
        RoutingActivationState::Failed {
            fault: RoutingFault::PublishQueueFull,
            last_good_generation: Some(generation),
        } if generation == active
    ));
    assert_eq!(failure.published_generation, Some(last_map.generation));

    // The next actual callback, not a guessed generation counter, is
    // the independent discriminator. Source samples for the rejected
    // plan have a different exact value at frame 0 on both channels.
    let observed = eng.run(1, PumpPolicy::Every(1)).unwrap();
    assert_offset(&observed, last_offset);
    for (channel, plane) in observed.pcm.iter().enumerate() {
        assert_ne!(
            plane[0].to_bits(),
            fixture_sample_f32(channel, rejected_offset).to_bits()
        );
    }
    assert_eq!(eng.rt_status().active_generation, last_map.generation);
    assert_eq!(eng.source_map(), Some(&last_map));
    let failure = eng.receipt().unwrap();
    assert_eq!(failure.request_id, Some(rejected_id));
    assert_eq!(failure.build_key.as_ref(), Some(&rejected_map.build_key));
    assert_eq!(failure.published_generation, Some(last_map.generation));
    assert_eq!(
        failure.observed_active_generation,
        Some(last_map.generation)
    );
    assert_eq!(failure.last_good_generation, Some(last_map.generation));
    assert!(matches!(
        failure.state,
        RoutingActivationState::Failed {
            fault: RoutingFault::PublishQueueFull,
            last_good_generation: Some(generation),
        } if generation == last_map.generation
    ));
    eng.collect();
}
