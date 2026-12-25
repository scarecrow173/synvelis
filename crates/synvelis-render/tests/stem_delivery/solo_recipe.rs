use super::*;

#[test]
fn named_bus_recipe_includes_outside_solo_audibility() {
    let (root, mut controller, bus, _) = bounce_input("bounce-outside-solo");
    let solo_target = {
        let unrelated = controller
            .live()
            .tracks
            .values()
            .find(|track| track.name == "track-17")
            .unwrap();
        let strip = controller
            .live()
            .routing
            .strip_of_track(unrelated.id)
            .unwrap()
            .id;
        controller
            .live()
            .control
            .targets
            .values()
            .find(|target| {
                target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Solo
            })
            .unwrap()
            .id
    };
    assert_eq!(
        controller.live().control.targets[&solo_target]
            .base
            .to_bits(),
        0.0_f64.to_bits()
    );
    let render = |controller: &ProjectController| {
        seal_bus_bounce(
            &freeze(controller, &root),
            bounce_request(controller, bus),
            &ExportJob::new(),
        )
        .unwrap()
    };
    let original = render(&controller);
    let expected = (4..9)
        .flat_map(|frame| {
            (0..2).flat_map(move |channel| {
                (fixture_sample_f32(channel, frame + 3) * 0.5).to_le_bytes()
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(bounce_wav_data(original.wav_bytes()), expected);
    assert!(expected.iter().any(|byte| *byte != 0));

    apply(
        &mut controller,
        ProjectOp::SetParameterBase {
            target: solo_target,
            value: 1.0,
        },
    );
    let soloed = render(&controller);
    assert_eq!(
        bounce_wav_data(soloed.wav_bytes()),
        vec![0; expected.len()],
        "unrelated Solo must silence the named input in actual offline PCM"
    );
    assert_ne!(
        original.evidence().recipe_key,
        soloed.evidence().recipe_key,
        "different actual named bus PCM must not share one recipe key"
    );

    apply(
        &mut controller,
        ProjectOp::SetParameterBase {
            target: solo_target,
            value: 0.0,
        },
    );
    let restored = render(&controller);
    assert_eq!(restored.wav_bytes(), original.wav_bytes());
    assert_eq!(
        restored.evidence().recipe_key,
        original.evidence().recipe_key
    );
    fs::remove_dir_all(root).unwrap();
}
