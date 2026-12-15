use ruviform_audio_core::SampleFormat;
use std::{fs, path::PathBuf};
use synvelis_player::lowering::EngineConfig;
use synvelis_player::{
    fixture::wav_pcm16,
    import::{ImportRequest, import_local},
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceRange, TimeAnchor,
};
use synvelis_render::{ExportRequest, OfflineRenderSupport, RenderSnapshot, TailPolicy};

pub struct Fixture(pub PathBuf, pub RenderSnapshot);
impl Fixture {
    pub fn new(name: &str) -> Self {
        Self::at_rate(name, 48000)
    }
    pub fn at_rate(name: &str, rate: u32) -> Self {
        Self::with_source(name, rate, |_| {})
    }
    pub fn with_source(name: &str, rate: u32, write: impl FnOnce(&mut [u8])) -> Self {
        let root = std::env::temp_dir().join(format!("delivery-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut c = ProjectController::new(
            Project::new(ProjectId::new(1037), "broadcast"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let media_root = root.join("media");
        let path = root.join("source.wav");
        let mut wav = wav_pcm16(2, rate, 65536);
        wav[44..].fill(0);
        write(&mut wav[44..]);
        fs::write(&path, wav).unwrap();
        let source_id = import_local(
            &mut c,
            &ImportRequest {
                path,
                staging_root: root.join("pending"),
                media_root: media_root.clone(),
                resume: None,
            },
        )
        .unwrap()
        .commit
        .source_id;
        let apply = |c: &mut ProjectController, op| {
            c.apply(Command {
                expected_revision: c.live_revision(),
                op,
            })
            .unwrap()
        };
        apply(
            &mut c,
            ProjectOp::AddTrack {
                name: "voice".to_owned(),
            },
        );
        let track_id = *c.live().tracks.keys().next().unwrap();
        apply(&mut c, ProjectOp::AddLane { track_id });
        apply(&mut c, ProjectOp::AddTrackStrip { track_id });
        let lane_id = *c.live().lanes.keys().next().unwrap();
        apply(
            &mut c,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, rate).unwrap()),
                    extent: ClipExtent::Absolute(MediaDuration::new(65536, 1, rate).unwrap()),
                },
                playback: ClipPlayback {
                    source_region: SourceRange::try_new(
                        SourceFrame::new(0).unwrap(),
                        SourceFrame::new(65536).unwrap(),
                    )
                    .unwrap(),
                    mapping: PlaybackMapping::Natural,
                },
            },
        );
        let snap = RenderSnapshot::freeze(&c, media_root);
        Self(root, snap)
    }
    pub fn request(&self, name: &str) -> ExportRequest {
        ExportRequest {
            engine: EngineConfig {
                sample_rate: 48000,
                channels: 2,
                block_frames: 257,
            },
            range_start: 0,
            range_end: 480,
            tail: Some(TailPolicy::None),
            preroll: 0,
            destination: self.0.join(name),
            replace_existing: false,
            wire_format: SampleFormat::S16,
            inserts: vec![],
            max_block: 257,
            clip_support: OfflineRenderSupport::Verified,
            plugin_state: None,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
