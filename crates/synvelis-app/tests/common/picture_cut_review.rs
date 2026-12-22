//! Shared deterministic Y′ inputs for the `FakeDriver` and GPUI picture-cut tests.
//! A typed input is not decoder or native-display evidence.

use std::{cell::RefCell, rc::Rc};

use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_ui::BackendReport;
use ruviform_video_core::{
    ColorInfo, ColorPrimaries, ColorRange, MatrixCoefficients, PixelFormat,
    TransferCharacteristics, VideoFrame,
};
use synvelis_app::SynvelisApp;
use synvelis_project::{
    Asset, AssetId, CounterIdGenerator, Project, ProjectController, ProjectId, ProjectRevision,
    Source, SourceId, SourceState,
    cue::CueAnchor,
    picture::{PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview},
    snapshot::ContentDigest,
};
use synvelis_workspace::{
    ProjectSession,
    picture_cuts::{CutReview, CutThreshold},
    session::EnginePort,
};

pub(crate) type Commits = Rc<RefCell<Vec<(ProjectRevision, Vec<i64>)>>>;

struct ObserveCommits(Commits);

impl EnginePort for ObserveCommits {
    fn on_project_revision(&mut self, p: &Project, revision: ProjectRevision) {
        let samples = p
            .cues
            .values()
            .map(|cue| match cue.anchor {
                CueAnchor::Absolute { frame, rate: 48000 } => frame,
                _ => panic!("expected exact project sample Cue"),
            })
            .collect();
        self.0.borrow_mut().push((revision, samples));
    }

    fn graph_builds(&self) -> u64 {
        self.0.borrow().len().try_into().unwrap()
    }

    fn last_built_revision(&self) -> ProjectRevision {
        self.0
            .borrow()
            .last()
            .map_or(ProjectRevision(0), |(revision, _)| *revision)
    }
}

fn frame(pts: i64, y: [u8; 4]) -> VideoFrame {
    let mut f = VideoFrame::new_owned(
        PixelFormat::Yuv420p,
        2,
        2,
        MediaTime::new(pts, TimeBase::new(1, 25).unwrap()),
    )
    .unwrap();
    f.set_color(ColorInfo {
        primaries: ColorPrimaries::Bt709,
        transfer: TransferCharacteristics::Bt709,
        matrix: MatrixCoefficients::Bt709,
        range: ColorRange::Full,
        hdr: None,
    });
    f.plane_mut(0).unwrap().data_mut().copy_from_slice(&y);
    f
}

pub(crate) fn controller_for_asset(
    digest: ContentDigest,
    stream_id: u32,
    duration: i64,
) -> ProjectController {
    let asset = AssetId::new(2);
    let source = SourceId::new(3);
    let mut p = Project::new(ProjectId::new(1), "picture review mount");
    p.assets.insert(
        asset,
        Asset {
            id: asset,
            digest: digest.to_string(),
        },
    );
    p.sources.insert(
        source,
        Source {
            id: source,
            asset_id: asset,
            content_digest: digest.to_string(),
            state: SourceState::Verified,
        },
    );
    let mut c = ProjectController::new(p, Box::new(CounterIdGenerator::new(50)));
    let clock = PictureClock { num: 1, den: 25 };
    PictureReview::prepare(
        &c,
        Some(PictureEditV1 {
            sequence_clock: clock,
            origin: PictureOrigin::Sample {
                frame: 400,
                rate: 48000,
            },
            items: vec![PictureItem::Clip(PictureRef {
                asset_id: asset,
                asset_digest: digest,
                stream_id,
                source_time_base: clock,
                source_in: 5,
                duration,
                source_end: 5 + duration + 17,
                vfr: None,
            })],
        }),
    )
    .unwrap()
    .accept(&mut c)
    .unwrap();
    c
}

pub(crate) fn app_for_controller(
    backend: &'static str,
    c: ProjectController,
) -> (SynvelisApp, Commits) {
    let commits = Rc::default();
    let mut app = SynvelisApp::new(BackendReport::available(backend, "picture-cuts".to_owned()));
    *app.workspace_mut().session_mut() =
        ProjectSession::with_engine(c, Box::new(ObserveCommits(Rc::clone(&commits))));
    (app, commits)
}

pub(crate) fn fixture(backend: &'static str, candidates: u16) -> (SynvelisApp, Commits) {
    let duration = (i64::from(candidates) + 1).max(8);
    let digest = ContentDigest::sha256(b"controlled 2x2 planar cut-review fixture");
    let c = controller_for_asset(digest, 0, duration);
    let source = SourceId::new(3);
    let epoch = 7;
    let mut review = CutReview::begin(&c, source, epoch, 48000, CutThreshold::default()).unwrap();
    for i in 0..=candidates {
        let y = if i % 2 == 0 {
            [20, 20, 230, 230]
        } else {
            [230, 230, 20, 20]
        };
        review
            .push(digest, epoch, Some(frame(5 + i64::from(i), y)))
            .unwrap();
    }
    let (mut app, commits) = app_for_controller(backend, c);
    app.install_picture_cut_review(review, epoch, 0..1_000_000)
        .unwrap();
    (app, commits)
}
