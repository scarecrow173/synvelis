//! Single-graph delivery: sample oracle, rollback, publish races and pins.
use ruviform_audio_core::SampleFormat;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_project::{
    BusId, BusKind, ConnectionKind, ContentDigest, ControlOwner, ParameterRole, PlaybackMapping,
    PortDirection, PortRole, ProjectController, ProjectId, ProjectOp, ProjectRevision,
    SemanticPortId, SourceState, StripId,
};
use synvelis_render::{
    ExportJob, ExportRequest, ExportStage, FrameInterval, PcmExpect, TailPolicy,
};
#[path = "support/delivery.rs"]
mod delivery;
use delivery::{
    add_clip, apply, controller, engine, freeze, import, leftover_temps, natural_playback, request,
    scratch,
};
use synvelis_render::export::bounce::{BounceRequest, seal_bus_bounce};
use synvelis_render::export::stems::{Publication, Stem, StemError, StemSet, export_stems};

fn fixture(label: &str) -> (PathBuf, ProjectController, Vec<Stem>, ExportRequest) {
    let root = scratch(label);
    let wav = root.join("source.wav");
    write_fixture(&wav, 2, 48_000, 1024).unwrap();
    let mut c = controller();
    let source = import(&mut c, &root, &wav).commit.source_id;
    let mut items = Vec::new();
    for i in 0..3_usize {
        apply(
            &mut c,
            ProjectOp::AddTrack {
                name: format!("stem_{i}"),
            },
        );
        let track_id = *c.live().tracks.keys().next_back().unwrap();
        apply(&mut c, ProjectOp::AddLane { track_id });
        let lane = *c.live().lanes.keys().next_back().unwrap();
        if c.live().routing.strip_of_track(track_id).is_none() {
            apply(&mut c, ProjectOp::AddTrackStrip { track_id });
        }
        let strip = c.live().routing.strip_of_track(track_id).unwrap().id;
        let offset = i * 7;
        add_clip(&mut c, lane, source, 0, 512, 48_000, offset as u64);
        let expect_pcm = Some(Box::new(move |planes: &[Vec<f32>]| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(ch, data)| {
                    data.len() == 508
                        && data.iter().enumerate().all(|(index, sample)| {
                            let expected = if index < 499 {
                                fixture_sample_f32(ch, index + 13 + offset)
                            } else {
                                0.0
                            };
                            sample.to_bits() == expected.to_bits()
                        })
                })
        }) as PcmExpect);
        items.push(Stem {
            strip,
            path: root.join(format!("stem{i}.wav")),
            tail: TailPolicy::Known(3 * i as u64 + 3),
            expect_pcm,
        });
    }
    let req = request(
        root.join("must-not-exist.wav"),
        engine(48_000, 2, 64),
        13,
        512,
        Some(TailPolicy::Known(9)),
        13,
        SampleFormat::F32,
        vec![],
        64,
    );
    (root, c, items, req)
}

#[test]
fn ordered_post_fader_taps_share_range_tail_and_do_not_mutate_live() {
    let (root, c, mut stems, req) = fixture("stems-ordered");
    let snapshot = freeze(&c, &root);
    let paths: Vec<_> = stems.iter().map(|s| s.path.clone()).collect();
    stems.reverse();
    let result = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, stems),
        &ExportJob::new(),
        None,
    )
    .unwrap();
    assert!(result.complete());
    assert_eq!(result.frames, 508);
    assert_eq!(result.outcomes.len(), 3);
    for (path, (_, published, _, digest)) in paths.iter().zip(&result.outcomes) {
        assert_eq!(path, published);
        assert_eq!(
            *digest,
            <[u8; 32]>::from(Sha256::digest(fs::read(path).unwrap()))
        );
    }
    assert_eq!(*c.live(), snapshot.project);
    assert_eq!(c.live_revision(), snapshot.ids.live_revision);
    assert!(!root.join("must-not-exist.wav").exists());
    assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
}

#[test]
fn loop_clip_keeps_exact_phase_on_its_post_fader_stem() {
    let (root, mut c, mut stems, req) = fixture("stems-loop");
    let clip_id = *c.live().clips.keys().next().unwrap();
    let mut playback = natural_playback(10, 3);
    playback.mapping = PlaybackMapping::Loop;
    apply(&mut c, ProjectOp::SetClipPlayback { clip_id, playback });
    let snapshot = freeze(&c, &root);
    stems[0].expect_pcm = Some(Box::new(|planes| {
        planes.len() == 2
            && planes.iter().enumerate().all(|(channel, plane)| {
                plane.len() == 508
                    && plane.iter().enumerate().all(|(frame, sample)| {
                        let expected = if frame < 499 {
                            fixture_sample_f32(channel, 10 + (frame + 13) % 3)
                        } else {
                            0.0
                        };
                        sample.to_bits() == expected.to_bits()
                    })
            })
    }));
    let receipt = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, stems),
        &ExportJob::new(),
        None,
    )
    .unwrap();
    assert!(receipt.complete());
    assert_eq!(receipt.frames, 508);
    assert_eq!(*c.live(), snapshot.project);
    assert_eq!(c.live_revision(), snapshot.ids.live_revision);
}

#[test]
fn failed_second_verification_drops_the_entire_staged_set() {
    let (root, c, mut stems, req) = fixture("stems-verify");
    let snapshot = freeze(&c, &root);
    stems[1].expect_pcm = Some(Box::new(|_| false));
    let result = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, stems),
        &ExportJob::new(),
        None,
    );
    assert!(
        matches!(result, Err(StemError::Failed(ExportStage::Verify, _))),
        "{result:?}"
    );
    assert!((0..3).all(|i| !root.join(format!("stem{i}.wav")).exists()));
    assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
}

#[test]
fn competing_create_at_publish_keeps_first_and_never_attempts_third() {
    let (root, c, mut stems, req) = fixture("stems-contended");
    let snapshot = freeze(&c, &root);
    let raced = stems[1].path.clone();
    stems[1].expect_pcm = Some(Box::new(move |_| {
        fs::write(&raced, b"owner").unwrap();
        true
    }));
    let mut result = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, stems),
        &ExportJob::new(),
        None,
    )
    .unwrap();
    assert!(!result.complete());
    assert!(matches!(result.outcomes[0].2, Publication::Published(_)));
    let Publication::Failed(failure) = &mut result.outcomes[1].2 else {
        panic!("failure receipt required")
    };
    assert_eq!(
        failure.kind(),
        ruviform_io_file::PublishFailureKind::DestinationExists
    );
    // Ruviform deliberately does not delete retained files on publish failure.
    // An explicit recovery handle authorizes cleanup of this stage only.
    if let Some(retained) = failure.take_recovery_handle() {
        retained.cleanup().unwrap();
    }
    assert!(matches!(result.outcomes[2].2, Publication::NotPublished));
    assert!(root.join("stem0.wav").exists());
    assert_eq!(fs::read(root.join("stem1.wav")).unwrap(), b"owner");
    assert!(!root.join("stem2.wav").exists());
    assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
}

#[test]
fn rejects_duplicates_unknown_tail_or_changed_snapshot_before_output() {
    for n in 0..6 {
        let (root, c, mut stems, req) = fixture("stems-rejected");
        let mut snapshot = freeze(&c, &root);
        let pin = match n {
            0 => {
                stems[1].strip = stems[0].strip;
                StemSet::freeze(&snapshot, req, stems)
            }
            1 => {
                stems[1].path = root.join("./stem0.wav");
                StemSet::freeze(&snapshot, req, stems)
            }
            2 => {
                stems[1].tail = TailPolicy::Estimated(2);
                StemSet::freeze(&snapshot, req, stems)
            }
            3 => {
                let pin = StemSet::freeze(&snapshot, req, stems);
                snapshot.project.clips.clear();
                pin
            }
            4 => {
                snapshot.project.sources.clear();
                StemSet::freeze(&snapshot, req, stems)
            }
            _ => {
                let pin = StemSet::freeze(&snapshot, req, stems);
                snapshot.ids.tempo_revision += 1;
                pin
            }
        };
        let result = export_stems(&snapshot, pin, &ExportJob::new(), None);
        assert!(matches!(
            result,
            Err(StemError::Failed(ExportStage::Preflight, _))
        ));
        assert!((0..3).all(|i| !root.join(format!("stem{i}.wav")).exists()));
        assert_eq!(leftover_temps(&root), Vec::<PathBuf>::new());
    }
}

fn bounce_port(c: &ProjectController, strip: StripId, direction: PortDirection) -> SemanticPortId {
    c.live().routing.strips[&strip]
        .port_ids
        .iter()
        .copied()
        .find(|id| {
            let port = &c.live().routing.ports[id];
            port.direction == direction && port.role == PortRole::Main
        })
        .unwrap()
}

fn bounce_input(label: &str) -> (PathBuf, ProjectController, BusId, PathBuf) {
    let root = scratch(label);
    let bytes = write_fixture(&root.join("source.wav"), 2, 48_000, 64).unwrap();
    let digest = ContentDigest::sha256(&bytes).to_string();
    let blob = root
        .join("media/blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap());
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::write(&blob, &bytes).unwrap();

    let mut c = controller();
    apply(
        &mut c,
        ProjectOp::RegisterAsset {
            digest: digest.clone(),
        },
    );
    let asset_id = *c.live().assets.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: digest,
        },
    );
    let source_id = *c.live().sources.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::SetSourceState {
            source_id,
            state: SourceState::Verified,
        },
    );
    apply(
        &mut c,
        ProjectOp::AddBus {
            kind: BusKind::Return,
            name: "source-bus".into(),
        },
    );
    let bus = c
        .live()
        .routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Return)
        .unwrap();
    let (bus_id, bus_strip) = (bus.id, bus.strip);
    let fader = c
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(bus_strip) && target.role == ParameterRole::Fader
        })
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let return_input_port = bounce_port(&c, bus_strip, PortDirection::Input);
    for offset in [3, 17] {
        apply(
            &mut c,
            ProjectOp::AddTrack {
                name: format!("track-{offset}"),
            },
        );
        let track_id = *c.live().tracks.keys().next_back().unwrap();
        apply(&mut c, ProjectOp::AddTrackStrip { track_id });
        apply(&mut c, ProjectOp::AddLane { track_id });
        let lane = *c.live().tracks[&track_id].lane_ids.last().unwrap();
        add_clip(&mut c, lane, source_id, 0, 16, 48_000, offset);
        if offset == 3 {
            let strip = c.live().routing.strip_of_track(track_id).unwrap().id;
            let source = bounce_port(&c, strip, PortDirection::Output);
            apply(
                &mut c,
                ProjectOp::AddConnection {
                    source,
                    destination: return_input_port,
                    kind: ConnectionKind::Main,
                    channel_map: None,
                },
            );
        }
    }
    (root, c, bus_id, blob)
}

fn bounce_request(c: &ProjectController, bus: BusId) -> BounceRequest {
    BounceRequest {
        project: c.live().project_id,
        revision: c.live_revision(),
        bus,
        range: FrameInterval::new(4, 9).unwrap(),
        sample_rate: 48_000,
        max_block: 2,
    }
}

fn bounce_wav_data(mut wav: &[u8]) -> &[u8] {
    assert_eq!(&wav[..4], b"RIFF");
    let len = u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize;
    assert_eq!(len + 8, wav.len());
    assert_eq!(&wav[8..12], b"WAVE");
    wav = &wav[12..];
    while wav.len() >= 8 {
        let len = u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize;
        let data = &wav[8..8 + len];
        if &wav[..4] == b"data" {
            return data;
        }
        wav = &wav[8 + len + (len & 1)..];
    }
    panic!("missing data chunk");
}

#[test]
fn detached_bounce_seals_only_the_named_post_fader_window() {
    let (root, c, bus, blob) = bounce_input("bounce-window");
    let input_bytes = fs::read(&blob).unwrap();
    let snapshot = freeze(&c, &root);
    let request = bounce_request(&c, bus);
    let audio = seal_bus_bounce(&snapshot, request, &ExportJob::new()).unwrap();
    let pcm = (4..9)
        .flat_map(|frame| {
            (0..2).flat_map(move |ch| (fixture_sample_f32(ch, frame + 3) * 0.5).to_le_bytes())
        })
        .collect::<Vec<_>>();
    assert_eq!(bounce_wav_data(audio.wav_bytes()), pcm);
    let e = audio.evidence();
    assert_eq!(e.project, request.project);
    assert_eq!(e.snapshot, snapshot.ids);
    assert_eq!(e.bus, bus);
    assert_eq!(
        e.port,
        bounce_port(
            &c,
            c.live().routing.buses[&bus].strip,
            PortDirection::Output
        )
    );
    assert_eq!(e.recipe.temporal.interval, request.range);
    assert_eq!(e.recipe.temporal.preroll_frames, 4);
    assert_eq!(e.recipe.temporal.tail_frames, 0);
    assert_eq!(e.recipe.temporal.pdc_frames, 0); // no hosted processors in this slice
    assert_eq!(e.recipe.key().unwrap(), e.recipe_key);
    assert_eq!(e.wav_sha256, ContentDigest::sha256(audio.wav_bytes()));
    assert_eq!(e.pcm_sha256, <[u8; 32]>::from(Sha256::digest(&pcm)));
    let other_blocks = seal_bus_bounce(
        &snapshot,
        BounceRequest {
            max_block: 3,
            ..request
        },
        &ExportJob::new(),
    )
    .unwrap();
    assert_eq!(other_blocks.wav_bytes(), audio.wav_bytes());
    assert_ne!(other_blocks.evidence().recipe_key, e.recipe_key);
    let repeated = seal_bus_bounce(&snapshot, request, &ExportJob::new()).unwrap();
    assert_eq!(repeated.evidence().recipe_key, e.recipe_key);
    assert_eq!(repeated.wav_bytes(), audio.wav_bytes());
    assert_eq!(c.live(), &snapshot.project);
    assert_eq!(c.live_revision(), request.revision);
    assert!(c.saved().is_none());
    assert_eq!(fs::read(&blob).unwrap(), input_bytes);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn detached_bounce_refuses_wrong_or_unverified_cancelled_inputs() {
    let (root, c, bus, blob) = bounce_input("bounce-refused");
    let snapshot = freeze(&c, &root);
    let request = bounce_request(&c, bus);
    for bad in [
        BounceRequest {
            project: ProjectId::new(41),
            ..request
        },
        BounceRequest {
            revision: ProjectRevision(request.revision.0 + 1),
            ..request
        },
        BounceRequest {
            bus: c.live().routing.master,
            ..request
        },
        BounceRequest {
            range: FrameInterval { start: 4, end: 4 },
            ..request
        },
        BounceRequest {
            range: FrameInterval {
                start: 4,
                end: 9_000_000,
            },
            ..request
        },
        BounceRequest {
            range: FrameInterval {
                start: 40_000_000,
                end: 40_000_005,
            },
            ..request
        },
    ] {
        assert!(matches!(
            seal_bus_bounce(&snapshot, bad, &ExportJob::new()),
            Err(StemError::Failed(ExportStage::Preflight, _))
        ));
    }
    let cancelled = ExportJob::new();
    cancelled.cancel.cancel();
    assert!(matches!(
        seal_bus_bounce(&snapshot, request, &cancelled),
        Err(StemError::Cancelled("preflight"))
    ));
    let mut bytes = fs::read(&blob).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&blob, &bytes).unwrap(); // synthetic fixture only
    assert!(matches!(
        seal_bus_bounce(&snapshot, request, &ExportJob::new()),
        Err(StemError::Failed(ExportStage::Prepare, _))
    ));
    assert_eq!(fs::read(&blob).unwrap(), bytes);
    assert_eq!(c.live_revision(), request.revision);
    assert_eq!(c.live(), &snapshot.project);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    assert!(c.saved().is_none());
    fs::remove_dir_all(root).unwrap();
}
