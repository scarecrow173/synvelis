//! A stopped Off commit republishes the Project through the existing engine
//! port. A domain preview alone must not change the running graph.

use super::*;
use ruviform_audio::typed::ProcessError;
use synvelis_project::strip_channel_target_id;

const FRAMES: usize = 32;

fn process(f: &mut DomainFixture, gains: [f32; 2]) {
    let start = f.app.controller_observed_clock().unwrap().0.frame();
    let device = f.control.device_input().unwrap();
    for _ in 0..4 {
        let _ = f.control.pump_prefetch();
    }
    let measured = allocation_counter::measure(|| f.callback.process(FRAMES).unwrap());
    assert_eq!((measured.count_total, measured.count_current), (0, 0));
    assert_eq!(
        f.app.controller_observed_clock().unwrap().0.frame(),
        start + FRAMES as u64
    );
    let pcm = f.callback.rt().output_reader(device).unwrap();
    for (ch, gain) in gains.into_iter().enumerate() {
        for (offset, &sample) in pcm.data.channel(ch).unwrap()[..FRAMES].iter().enumerate() {
            let frame = usize::try_from(start).unwrap() + offset;
            let expected = fixture_sample_f32(ch, frame) * gain;
            // Mute emits silence. A zero fader multiplies the signed input.
            if expected == 0.0 {
                assert_eq!(sample.abs().to_bits(), 0, "frame {frame}, channel {ch}");
            } else {
                assert_eq!(
                    sample.to_bits(),
                    expected.to_bits(),
                    "frame {frame}, channel {ch}"
                );
            }
        }
    }
    assert_eq!(f.control.non_finite_stats().affected_samples, 0);
}

#[test]
fn rt_oversized_callback_cannot_release_pending_cc_or_advance_the_device_clock() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let rev = revision(&f.app);
    let frame = f.app.controller_observed_clock().unwrap().0.frame();
    f.pa.push(cc(&f.app, DOMAIN, frame + 1, 0));
    f.pa.push(cc(&f.app, DOMAIN, frame + FRAMES as u64 + 1, 127));
    process(&mut f, [0.5; 2]);
    pump(&mut f, 1);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);
    let before = f.app.controller_observed_clock().unwrap();
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            f.callback.process(BLOCK + 1),
            Err(ProcessError::FramesExceedMax { got, max: BLOCK }) if got == BLOCK + 1
        ));
    });
    assert_eq!((measured.count_total, measured.count_current), (0, 0));
    pump(&mut f, 2);
    assert_eq!(f.app.controller_observed_clock().unwrap(), before);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    assert_eq!(revision(&f.app), rev);
    process(&mut f, [0.5; 2]);
    pump(&mut f, 3);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 0);
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
}

fn pump(f: &mut DomainFixture, ms: u64) {
    f.app.set_ui_now(ms);
    f.app.ui_pump();
}

fn send(f: &mut DomainFixture, ms: u64, a: Option<u8>, b: Option<u8>, gains: [f32; 2]) {
    f.enqueue_cc(a, b);
    process(f, gains);
    pump(f, ms);
}

#[test]
fn rt_stopped_cc_fader_commit_undo_redo_drive_actual_stereo_pcm() {
    for (from, raw, value, gain) in [
        (127, 0, 0.0_f64, 0.0_f32),
        (0, 64, 64.0 / 127.0, 64.0 / 127.0),
        (0, 127, 1.0, 1.0),
    ] {
        let mut f = DomainFixture::new(AutomationMode::Off);
        let before = f.app.workspace().session().project().clone();
        let rev = revision(&f.app);
        let generation = f.control.rt_status().active_generation;
        send(&mut f, 0, Some(from), None, [0.5; 2]);
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        send(&mut f, 1, Some(raw), None, [0.5; 2]);
        assert_eq!(f.reference(f.ta), value.to_bits());
        assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
        send(&mut f, 1, Some(raw), None, [0.5; 2]);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::MatchedReference)
        );
        pump(&mut f, 250);
        assert_eq!(revision(&f.app), rev);
        assert_eq!(f.app.workspace().session().project(), &before);
        pump(&mut f, 251);
        assert_eq!(revision(&f.app).0, rev.0 + 1);
        assert_eq!(f.base_value(f.ta), value.to_bits());
        let committed = f.app.workspace().session().project().clone();
        assert_eq!(f.control.rt_status().active_generation, generation);
        process(&mut f, [gain; 2]);
        assert_ne!(f.control.rt_status().active_generation, generation);
        pump(&mut f, 252);
        assert_eq!(revision(&f.app).0, rev.0 + 1);
        assert!(f.app.workspace_mut().session_mut().undo().unwrap());
        assert_eq!(f.app.workspace().session().project(), &before);
        process(&mut f, [0.5; 2]);
        assert!(f.app.workspace_mut().session_mut().redo().unwrap());
        assert_eq!(f.app.workspace().session().project(), &committed);
        process(&mut f, [gain; 2]);
    }
}

#[test]
fn rt_stopped_cc_pan_and_mute_use_the_second_port_without_moving_the_fader() {
    for role in [ParameterRole::Pan, ParameterRole::Mute] {
        let pan = role == ParameterRole::Pan;
        let mut f = DomainFixture::with_app(AutomationMode::Off, Scratch::new(), app(), |c| {
            let track = *c.live().tracks.keys().next().unwrap();
            let strip_id = c.live().routing.strip_of_track(track).unwrap().id;
            if pan {
                apply(c, ProjectOp::SetStripPan { strip_id, pan: 0.5 });
            }
            strip_channel_target_id(c.live(), strip_id, role).unwrap()
        });
        let before = f.app.workspace().session().project().clone();
        let rev = revision(&f.app);
        let initial = if pan {
            0.5 * std::f32::consts::FRAC_1_SQRT_2
        } else {
            0.5
        };
        send(&mut f, 0, None, Some(0), [initial; 2]);
        let expected = if pan {
            ControllerDomainStatus::PickupWaiting
        } else {
            ControllerDomainStatus::MatchedReference
        };
        assert_eq!(f.status(f.b), Some(expected));
        send(
            &mut f,
            1,
            None,
            Some(if pan { 127 } else { 64 }),
            [initial; 2],
        );
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        assert_eq!(f.reference(f.tb), 1.0_f64.to_bits());
        assert_eq!(f.app.workspace().session().project(), &before);
        pump(&mut f, 251);
        assert_eq!(revision(&f.app).0, rev.0 + 1);
        assert_eq!(f.base_value(f.tb), 1.0_f64.to_bits());
        let hard_right = [0.5 * std::f32::consts::FRAC_PI_2.cos(), 0.5];
        process(&mut f, if pan { hard_right } else { [0.0; 2] });
        assert!(f.app.workspace_mut().session_mut().undo().unwrap());
        assert_eq!(f.app.workspace().session().project(), &before);
        process(&mut f, [initial; 2]);
    }
}
