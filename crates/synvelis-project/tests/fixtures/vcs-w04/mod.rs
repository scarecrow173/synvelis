use synvelis_project::snapshot::{
    BlobProbe, BlobRead, ImmutableSnapshot, SnapshotCancel, SnapshotResolver,
};
use synvelis_project::{Asset, AssetId, Project, ProjectId, ProjectRevision, Track, TrackId};

pub const DRUMS: TrackId = TrackId::new(1);
pub const BASS: TrackId = TrackId::new(2);
pub const NEW_ID: u128 = 3;
pub const NEW_ASSET: AssetId = AssetId::new(NEW_ID);

pub fn base() -> Project {
    let mut project = Project::new(ProjectId::new(42), "song");
    add_track(&mut project, DRUMS, "drums");
    add_track(&mut project, BASS, "bass");
    project
}

pub fn add_track(project: &mut Project, id: TrackId, name: &str) {
    project.tracks.insert(
        id,
        Track {
            id,
            name: name.into(),
            lane_ids: vec![],
        },
    );
    project.id_watermark = project.id_watermark.max(id.raw() + 1);
}

pub fn rename_track(project: &Project, id: TrackId, name: &str) -> Project {
    let mut project = project.clone();
    project.tracks.get_mut(&id).unwrap().name = name.into();
    project
}

pub fn add_asset(project: &mut Project) {
    project.assets.insert(
        NEW_ASSET,
        Asset {
            id: NEW_ASSET,
            digest: format!("sha256:{}", "a".repeat(64)),
        },
    );
    project.id_watermark = project.id_watermark.max(NEW_ID + 1);
}

pub fn capture(project: &Project, blobs: Option<&dyn BlobProbe>) -> ImmutableSnapshot {
    SnapshotResolver::new()
        .capture_project(project, ProjectRevision(0), &SnapshotCancel::new(), blobs)
        .unwrap()
}

pub struct PresentAsset;

impl BlobProbe for PresentAsset {
    fn probe(&self, _: &str) -> BlobRead {
        BlobRead::Present(vec![0])
    }
}

pub struct MissingAsset;

impl BlobProbe for MissingAsset {
    fn probe(&self, _: &str) -> BlobRead {
        BlobRead::Absent
    }
}
