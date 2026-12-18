//! One scratch transaction. Delegate domain validation and mutation to existing project ops.
//! Read each actual allocator value separately; never predict later IDs via arithmetic.
use std::cell::Cell;
use synvelis_project::{
    AssetId, ClipId, ClipPlacement, ClipPlayback, ContentDigest, Error, IdGenerator, LaneId,
    Operation, Project, ProjectOp, SourceId, SourceState,
};

pub(super) struct VerifiedCopy<'a> {
    pub digest: ContentDigest,
    pub lane: LaneId,
    pub placement: ClipPlacement,
    pub playback: ClipPlayback,
    pub ids: &'a Cell<Option<(AssetId, SourceId, ClipId)>>,
}

fn step(project: &mut Project, ids: &mut dyn IdGenerator, op: &ProjectOp) -> Result<(), Error> {
    op.validate(project)?;
    op.apply(project, ids)
}

impl Operation for VerifiedCopy<'_> {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        if !project.lanes.contains_key(&self.lane) {
            return Err(Error::NotFound(self.lane.to_string()));
        }
        Ok(())
    }
    fn apply(&self, p: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        let digest = self.digest.to_string();
        let asset = AssetId::new(ids.peek());
        step(
            p,
            ids,
            &ProjectOp::RegisterAsset {
                digest: digest.clone(),
            },
        )?;
        let source = SourceId::new(ids.peek());
        step(
            p,
            ids,
            &ProjectOp::RegisterSource {
                asset_id: asset,
                content_digest: digest,
            },
        )?;
        step(
            p,
            ids,
            &ProjectOp::SetSourceState {
                source_id: source,
                state: SourceState::Verified,
            },
        )?;
        let clip = ClipId::new(ids.peek());
        step(
            p,
            ids,
            &ProjectOp::AddClip {
                lane_id: self.lane,
                source_id: source,
                placement: self.placement,
                playback: self.playback,
            },
        )?;
        self.ids.set(Some((asset, source, clip)));
        Ok(())
    }
}

// Only called after ProjectSession::apply accepted VerifiedCopy. The sole
// successful path of its Operation::apply records all three actual IDs.
pub(super) fn committed_ids(
    ids: &Cell<Option<(AssetId, SourceId, ClipId)>>,
) -> (AssetId, SourceId, ClipId) {
    ids.get()
        .expect("successful VerifiedCopy records all three IDs")
}
