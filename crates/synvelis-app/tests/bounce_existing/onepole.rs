//! Saved first-party state → restored production DSP → selected post-fader WAV → one Undo.
use super::{app, fixture, leaf};
use crate::bounce_fixture::Fixture;
use std::{collections::BTreeMap, fs};
use synvelis_project::{
    ContentDigest, ControlOwner, ParameterRole, ProcessorBinding, ProcessorId, ProjectOp,
};
use synvelis_render::{ExportJob, processor::onepole_preset::OnePoleFrameZero};

fn install(f: &mut Fixture) -> ProcessorId {
    let s = f.app.workspace_mut().session_mut();
    let bus_strip = s.project().routing.buses[&f.source.bus].strip;
    let fader = s
        .project()
        .control
        .targets
        .values()
        .find(|t| t.role == ParameterRole::Fader && t.owner == ControlOwner::Strip(bus_strip))
        .unwrap()
        .id;
    s.apply(
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
        s.revision(),
    )
    .unwrap();
    // A second copy goes to the master only, so mastering instead of the named tap fails the PCM oracle.
    let clip = s.project().clips.values().next().unwrap().clone();
    s.apply(
        ProjectOp::AddClip {
            lane_id: f.dest.lane,
            source_id: clip.source_id,
            placement: clip.placement,
            playback: clip.playback,
        },
        s.revision(),
    )
    .unwrap();
    s.apply(
        ProjectOp::InsertProcessor {
            strip_id: bus_strip,
            index: 0,
            name: "Restored one-pole".into(),
            binding: ProcessorBinding::Resolved(OnePoleFrameZero::plugin_ref()),
            sidechain_input: false,
        },
        s.revision(),
    )
    .unwrap();
    let id = *s.project().routing.processors.keys().next_back().unwrap();
    f.source.revision = s.revision();
    f.app.project_save().unwrap();
    id
}

fn data(wav: &[u8]) -> &[u8] {
    assert_eq!(&wav[..4], b"RIFF");
    let mut at = 12;
    while at + 8 <= wav.len() {
        let n = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        if &wav[at..at + 4] == b"data" {
            return &wav[at + 8..at + 8 + n];
        }
        at += 8 + n + (n % 2);
    }
    panic!("verified WAV has no data");
}

#[test]
fn strict_frame_zero_onepole_restores_reloaded_state_and_bounces_post_fader_pcm_in_one_edit() {
    for delay in [2, 3] {
        let mut f = fixture();
        let processor = install(&mut f);
        let preset = OnePoleFrameZero::new(48_000, 2, -0.25, delay).unwrap();
        let save = f
            .app
            .save_bounce_onepole_presets(48_000, &BTreeMap::from([(processor, preset)]))
            .unwrap();
        assert!(save.summary.exact_eligible());
        let manifest = save.manifest_name.unwrap();
        // No live instance or in-memory preset survives the reopen.
        let mut opened = app();
        opened.project_open(f.root.0.to_str().unwrap()).unwrap();
        let before = opened.workspace().session().project().clone();
        let job = ExportJob::new();
        let mut ticket = opened
            .prepare_existing_bounce(f.source, f.dest, &job)
            .unwrap();
        let audio = ticket.preview().audio();
        assert_eq!(audio.onepole_manifest(), Some(manifest.as_str()));
        let recipe = &audio.evidence().recipe;
        assert_eq!(recipe.temporal.pdc_frames, u64::from(delay));
        assert_eq!(recipe.temporal.preroll_frames, 2);
        assert_eq!(
            recipe.closure.plugin_states[&processor].digest,
            ContentDigest::sha256(&preset.encode())
        );
        let mut previous = [0.0_f32; 2];
        let mut expected = Vec::new();
        for frame in 0..9 {
            for (ch, value) in previous.iter_mut().enumerate() {
                *value = *value * -0.25 + synvelis_player::fixture::fixture_sample_f32(ch, frame);
                if frame >= 2 {
                    expected.extend_from_slice(&(*value * 0.5).to_le_bytes());
                }
            }
        }
        assert_eq!(data(audio.wav_bytes()), expected);
        let path = leaf(&f.root.0, &audio.evidence().wav_sha256.to_string());
        assert!(!path.exists());
        #[cfg(target_os = "linux")]
        let applied = opened
            .publish_and_adopt_bounce(&mut ticket, &job)
            .unwrap()
            .applied;
        #[cfg(not(target_os = "linux"))]
        let applied = {
            // This OS has not demonstrated new-leaf durability. Exercise only existing-blob adoption.
            fs::write(&path, audio.wav_bytes()).unwrap();
            opened.adopt_existing_bounce(&mut ticket, &job).unwrap()
        };
        assert_eq!(data(&fs::read(path).unwrap()), expected);
        assert_eq!(
            opened.workspace().session().project().clips[&applied.clip].lane_id,
            f.dest.lane
        );
        let after = opened.workspace().session().project().clone();
        assert_eq!(after.routing, before.routing);
        assert_eq!(after.control, before.control);
        assert!(opened.workspace_mut().session_mut().undo().unwrap());
        assert_eq!(opened.workspace().session().project(), &before);
        assert!(opened.workspace_mut().session_mut().redo().unwrap());
        assert_eq!(opened.workspace().session().project(), &after);
        opened.project_save().unwrap();
        let mut reopened = app();
        reopened.project_open(f.root.0.to_str().unwrap()).unwrap();
        assert_eq!(reopened.workspace().session().project(), &after);
        let observed = super::audition_derived(&reopened, &f.root.0, applied);
        for (ch, channel) in observed.iter().enumerate() {
            for (i, sample) in channel.iter().enumerate() {
                let bytes = if (17..24).contains(&i) {
                    let offset = ((i - 17) * 2 + ch) * 4;
                    expected[offset..offset + 4].try_into().unwrap()
                } else {
                    [0; 4]
                };
                assert_eq!(
                    sample.to_le_bytes(),
                    bytes,
                    "delay {delay}, channel {ch}, frame {i}"
                );
            }
        }
    }
}

#[test]
fn replacement_geometry_and_incomplete_or_changed_preset_refuse_before_publication() {
    let mut f = fixture();
    let id = install(&mut f);
    let job = ExportJob::new();
    let before = f.app.workspace().session().project().clone();
    assert!(
        f.app
            .prepare_existing_bounce(f.source, f.dest, &job)
            .is_err()
    );
    assert!(
        f.app
            .save_bounce_onepole_presets(48_000, &BTreeMap::new())
            .is_err()
    );
    let p = OnePoleFrameZero::new(48_000, 2, -0.25, 2).unwrap();
    f.app
        .save_bounce_onepole_presets(48_000, &BTreeMap::from([(id, p)]))
        .unwrap();
    let mut req = f.source;
    req.sample_rate = 44_100;
    assert!(f.app.prepare_existing_bounce(req, f.dest, &job).is_err());
    let mut ticket = f
        .app
        .prepare_existing_bounce(f.source, f.dest, &job)
        .unwrap();
    let old_output = leaf(
        &f.root.0,
        &ticket.preview().audio().evidence().wav_sha256.to_string(),
    );
    let changed = OnePoleFrameZero::new(48_000, 2, -0.125, 3).unwrap();
    f.app
        .save_bounce_onepole_presets(48_000, &BTreeMap::from([(id, changed)]))
        .unwrap();
    assert!(matches!(
        f.app.publish_and_adopt_bounce(&mut ticket, &job),
        Err(synvelis_app::bounce_copy::PublishBounceError::Adoption(
            super::E::Stale
        ))
    ));
    // Re-select the new saved preset, then damage only that exact immutable
    // input. Neither a previously prepared ticket nor a fresh render may use it.
    let mut newest = f
        .app
        .prepare_existing_bounce(f.source, f.dest, &job)
        .unwrap();
    let new_out = leaf(
        &f.root.0,
        &newest.preview().audio().evidence().wav_sha256.to_string(),
    );
    let digest = ContentDigest::sha256(&changed.encode());
    let blob = f
        .root
        .0
        .join("plugin-state/blobs")
        .join(synvelis_project::plugin_state::digest_hex(&digest));
    let mut bytes = fs::read(&blob).unwrap();
    assert_eq!(bytes, changed.encode());
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(blob, bytes).unwrap();
    assert!(
        f.app
            .prepare_existing_bounce(f.source, f.dest, &job)
            .is_err()
    );
    assert!(matches!(
        f.app.publish_and_adopt_bounce(&mut newest, &job),
        Err(synvelis_app::bounce_copy::PublishBounceError::Adoption(
            super::E::Stale
        ))
    ));
    assert!(!new_out.exists());
    assert!(!old_output.exists());
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(f.app.workspace().session().revision(), f.source.revision);
}
