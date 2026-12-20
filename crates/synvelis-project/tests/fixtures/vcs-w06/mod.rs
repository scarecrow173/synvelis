use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use synvelis_project::diff::{ComparisonDomain, ComparisonDomains};
use synvelis_project::merge::{
    ConflictSelection, MergeBudget, MergeInput, MergePlan, MergePlanSource, PinnedMergeInput,
    ResolveIntent, ResolveOutcome, plan_merge, resolve_merge,
};
use synvelis_project::{
    ContentDigest, CounterIdGenerator, ImmutableSnapshot, Project, ProjectController, ProjectId,
    ProjectRevision, SnapshotCancel, SnapshotResolver, Track, TrackId,
};

pub const LEAD: TrackId = TrackId::new(1);
pub const BASS: TrackId = TrackId::new(2);

pub fn trio() -> [Project; 3] {
    let mut base = Project::new(ProjectId::new(760), "session");
    for (id, name) in [(LEAD, "lead"), (BASS, "bass")] {
        base.tracks.insert(
            id,
            Track {
                id,
                name: name.into(),
                lane_ids: vec![],
            },
        );
    }
    base.id_watermark = 3;
    let mut ours = base.clone();
    ours.tracks.get_mut(&LEAD).unwrap().name = "local lead".into();
    let mut theirs = base.clone();
    theirs.tracks.get_mut(&LEAD).unwrap().name = "remote lead".into();
    theirs.tracks.get_mut(&BASS).unwrap().name = "remote bass".into();
    [base, ours, theirs]
}

pub fn capture(project: &Project) -> ImmutableSnapshot {
    SnapshotResolver::new()
        .capture_project(project, ProjectRevision(0), &SnapshotCancel::new(), None)
        .unwrap()
}

pub fn writer(project: &Project) -> ProjectController {
    ProjectController::new(
        project.clone(),
        Box::new(CounterIdGenerator::new(project.id_watermark)),
    )
}

pub struct PinnedPlan {
    snapshots: [ImmutableSnapshot; 3],
    domains: ComparisonDomains,
    pub plan: MergePlan,
}

impl PinnedPlan {
    pub fn new(snapshots: [ImmutableSnapshot; 3], domains: &[ComparisonDomain]) -> Self {
        let domains = ComparisonDomains(domains.iter().copied().collect());
        let plan = plan_merge(&Self::input(&snapshots, &domains)).unwrap();
        Self {
            snapshots,
            domains,
            plan,
        }
    }

    fn input<'a>(
        snapshots: &'a [ImmutableSnapshot; 3],
        domains: &ComparisonDomains,
    ) -> MergeInput<'a> {
        let [base, ours, theirs] = snapshots;
        MergeInput {
            base,
            ours,
            theirs,
            domains: domains.clone(),
            budget: MergeBudget::default(),
        }
    }

    pub fn intent(&self, choice: ConflictSelection) -> Result<ResolveIntent, ResolveOutcome> {
        let plan_digest = self.plan.digest();
        let projection = resolve_merge(self, plan_digest, &SnapshotCancel::new())?;
        assert_eq!(projection.conflicts().len(), 1);
        Ok(ResolveIntent {
            plan_digest,
            selections: [(0, choice)].into(),
            expected_project_revision: ProjectRevision(0),
            expected_target_fingerprint: projection.expected_target_fingerprint()?,
            approval_ticket: "w06-merge-approval".into(),
        })
    }
}

impl MergePlanSource for PinnedPlan {
    fn load(&self, digest: ContentDigest) -> Option<PinnedMergeInput<'_>> {
        (digest == self.plan.digest()).then(|| PinnedMergeInput {
            plan: &self.plan,
            input: Self::input(&self.snapshots, &self.domains),
        })
    }
}

pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = synvelis_test_support::test_tmp_dir().join(format!(
            "synvelis-w06-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
