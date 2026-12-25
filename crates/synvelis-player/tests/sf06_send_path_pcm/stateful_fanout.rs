//! A single stateful strip insert feeds main, pre- and post-fader
//! routes. The static test processor counts actual callback entry
//! and changes its gain per call, so a duplicate or skipped call
//! cannot be hidden behind equivalent stateless audio.

use std::sync::{Arc, atomic::AtomicUsize};

use ruviform_audio::typed::{GraphProcessor, NodeIo};
use ruviform_rt::RtContext;
use synvelis_player::{StaticProcessorHost, routing_lower::GainProcessor};
use synvelis_project::{MappingResolution, ProcessorBinding, SemanticNodeRef};

use super::*;

struct PerCallbackGain {
    calls: u8,
    observed: Arc<AtomicUsize>,
}

impl GraphProcessor for PerCallbackGain {
    fn process(&mut self, io: &mut NodeIo<'_>, ctx: &RtContext) {
        self.calls = self
            .calls
            .checked_add(1)
            .expect("bounded test callback count");
        self.observed.fetch_add(1, Ordering::Relaxed);
        GainProcessor::new(f32::from(self.calls) * 0.25).process(io, ctx);
    }
}

#[test]
#[allow(clippy::too_many_lines)] // one stateful callback / multiple existing routes / exact PCM scenario
fn one_stateful_insert_executes_once_per_callback_across_main_pre_and_post_fanout() {
    let root = scratch("stateful-fanout");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, "stateful.wav", 4_800)
        .commit
        .source_id;
    let (track, lane) = add_track_strip(&mut c);
    add_clip(&mut c, lane, source, 0, 768, 0);
    let strip = strip_of_track(c.live(), track);
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "stateful per-callback fixture".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "test.stateful-fanout".into(),
            },
            sidechain_input: false,
        },
    );
    let processor = *c.live().routing.processors.keys().next_back().unwrap();
    let fader = strip_fader_target(&c, strip);
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let master = master_strip(c.live());
    wire_sends(
        &mut c,
        master,
        &[
            (strip, SendTap::PreFader, 0.5),
            (strip, SendTap::PostFader, 0.25),
        ],
    );
    let pre = c
        .live()
        .routing
        .sends
        .values()
        .find(|send| send.tap == SendTap::PreFader)
        .unwrap()
        .id;
    let post = c
        .live()
        .routing
        .sends
        .values()
        .find(|send| send.tap == SendTap::PostFader)
        .unwrap()
        .id;

    // Mint one fixture instance, with private state and an independent
    // callback-entry tally. Neither preparation nor publication may
    // execute it or create a second live DSP for the fanout.
    let observed = Arc::new(AtomicUsize::new(0));
    let mut host = StaticProcessorHost::new();
    host.insert(
        processor,
        Box::new(PerCallbackGain {
            calls: 0,
            observed: Arc::clone(&observed),
        }),
    );
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(host));
    let revision = c.live_revision();
    let media = root.join("media");
    let canonical = |_: SourceId| Some(canonical_format());
    let deps = RoutingDeps {
        canonical_of: &canonical,
        clips: c
            .live()
            .clips
            .values()
            .map(|clip| prepare(c.live(), clip.source_id, &media, &prefetch()).unwrap())
            .collect(),
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    };
    let prepared = eng
        .prepare(&request(1, revision), c.live(), revision, deps)
        .unwrap()
        .expect_built();
    assert_eq!(observed.load(Ordering::Relaxed), 0);
    let map = prepared.source_map.clone();
    assert_eq!(map.project_revision, revision);
    assert_eq!(
        map.semantic_nodes
            .keys()
            .filter(|node| matches!(node, SemanticNodeRef::Processor(_)))
            .count(),
        1
    );
    assert!(matches!(
        map.semantic_nodes[&SemanticNodeRef::Processor(processor)],
        MappingResolution::Resolved(_)
    ));
    assert_eq!(map.send_taps[&pre].node, map.send_taps[&post].node);
    assert_ne!(map.send_taps[&pre].port, map.send_taps[&post].port);
    eng.publish(prepared, c.live(), revision).unwrap();
    assert_eq!(observed.load(Ordering::Relaxed), 0);

    // A single callback's processed clip sample reaches all routes:
    // dry = g*x*.5; pre = g*x*.5; post = g*x*.5*.25.
    // Sum = g*x*1.125, where the independent per-block oracle g
    // is .25, .50, .75, 1.0. A duplicate call would change g and the
    // tally; a wrong tap would change the sum. Fourth block is real
    // silence, not an omitted callback or a skipped observation.
    for block in 0..4 {
        let report = eng.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(observed.load(Ordering::Relaxed), block + 1);
        assert_eq!(report.frames, 256);
        assert_eq!(report.pcm.len(), 2);
        let gain = f32::from(u8::try_from(block + 1).unwrap()) * 0.25;
        for (channel, plane) in report.pcm.iter().enumerate() {
            assert_eq!(plane.len(), 256);
            if block < 3 {
                assert!(plane.iter().any(|sample| *sample != 0.0));
            }
            for (frame, sample) in plane.iter().enumerate() {
                let absolute = block * 256 + frame;
                let expected = if absolute < 768 {
                    fixture_sample_f32(channel, absolute) * gain * 1.125
                } else {
                    0.0
                };
                assert_eq!(
                    sample.to_bits(),
                    expected.to_bits(),
                    "block {block} ch {channel} frame {frame}"
                );
            }
        }
    }
    assert_eq!(eng.source_map(), Some(&map));
    assert!(matches!(
        eng.receipt().unwrap().state,
        synvelis_project::RoutingActivationState::Active { .. }
    ));
}
