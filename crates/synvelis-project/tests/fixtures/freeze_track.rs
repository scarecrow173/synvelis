//! One closed natural clip and its independent PCM oracle, shared with the App test.
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, ContentDigest, ControlOwner, MediaDuration,
    MediaTimeValue, ParameterRole, ParameterTargetId, PlaybackMapping, ProjectController,
    ProjectOp, SourceFrame, SourceId, SourceRange, TimeAnchor, TrackId,
};

pub fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

pub fn add_cut(c: &mut ProjectController, source_id: SourceId) -> (TrackId, ParameterTargetId) {
    apply(c, ProjectOp::AddTrack { name: "cut".into() });
    let track_id = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id });
    apply(c, ProjectOp::AddLane { track_id });
    let lane_id = c.live().tracks[&track_id].lane_ids[0];
    apply(
        c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(62, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(4, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(1).unwrap(),
                    SourceFrame::new(5).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    let strip = c.live().routing.strip_of_track(track_id).unwrap().id;
    let fader = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == ParameterRole::Fader)
        .unwrap()
        .id;
    (track_id, fader)
}

// PCM16 fixture frames [1,5) cross the first 64-frame boundary. Values are
// exact multiples of 16, so the expected canonical samples are dyadic.
pub fn sample(ch: usize, frame: usize) -> f32 {
    let input: [[i16; 4]; 2] = [[-2017, -1986, -1955, -1924], [-2010, -1979, -1948, -1917]];
    if (62..66).contains(&frame) {
        f32::from(input[ch][frame - 62]) / 2048.0
    } else {
        0.0
    }
}

pub fn raw_pcm_digest() -> [u8; 32] {
    let mut bytes = b"synvelis/track-freeze/pcm/v1\0".to_vec();
    bytes.extend(48_000u32.to_le_bytes());
    bytes.extend(2u32.to_le_bytes());
    bytes.extend(66u64.to_le_bytes());
    for frame in 0..66 {
        for ch in 0..2 {
            bytes.extend(sample(ch, frame).to_le_bytes());
        }
    }
    *ContentDigest::sha256(&bytes).as_bytes()
}
