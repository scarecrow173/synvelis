//! Bounded review projection. Displaying a candidate has no Cue authority.
use std::ops::Range;

use ruviform_media_core::MediaTime;
use ruviform_ui::view::{
    A11ySpec, CellValue, ComponentKey, ComponentSpec, ComponentVisualState, TableSpec, ViewSpec,
};
use synvelis_project::{ProjectController, ProjectRevision};

use super::{CutError, CutProposal, CutReview};

/// Opaque selection for one candidate from one live review. Never persist it
/// or re-resolve a click using a row number from a refreshed page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CutCandidateKey {
    review: u64,
    pts: i64,
}

/// Display evidence from exactly the frame pair that produced a candidate.
#[derive(Clone, Copy, Debug)]
pub struct CutCandidateRow {
    /// Key captured from the page the reviewer actually saw.
    pub key: CutCandidateKey,
    /// Integer source PTS, Y′ deltas, ROI, project sample and provenance.
    pub evidence: CutProposal,
}

/// One bounded page in presentation order. Absence of rows means no
/// candidates for this viewport, not that a shot boundary was confirmed.
#[derive(Debug)]
pub struct CutReviewPage {
    rows: Vec<CutCandidateRow>,
    total: usize,
    project_rate: u32,
}

impl CutReviewPage {
    /// Maximum candidate rows per immutable presentation page.
    pub const MAX_ROWS: usize = 256;

    /// Immutable rows in increasing source PTS and nondecreasing project time.
    #[must_use]
    pub fn rows(&self) -> &[CutCandidateRow] {
        &self.rows
    }

    /// Count in the requested viewport, including off-page rows.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.total
    }

    /// Backend-neutral read-only table. An owning surface can retain each
    /// key at selection time and separately present an explicit adopt action.
    #[must_use]
    pub fn view_spec(&self) -> ViewSpec {
        let project_rate = self.project_rate;
        let columns = [
            "Project sample",
            "Previous PTS",
            "Current PTS",
            "Y′ range",
            "Raw SAD",
            "Clipped SAD",
            "Score",
            "Out-of-range pairs",
            "ROI",
            "Algorithm",
        ];
        let rows = self
            .rows
            .iter()
            .map(|row| {
                let p = row.evidence;
                let delta = p.delta;
                [
                    format!("{} @ {project_rate} Hz", p.sample),
                    pts_text(delta.anchor_pts),
                    pts_text(delta.current_pts),
                    format!("{:?}", delta.range),
                    delta.raw_sad.to_string(),
                    delta.clipped_sad.to_string(),
                    format!("{}/{}", delta.clipped_sad, delta.denominator),
                    delta.out_of_range_pairs.to_string(),
                    format!(
                        "{},{} {}x{}",
                        delta.roi.x, delta.roi.y, delta.roi.width, delta.roi.height
                    ),
                    p.algorithm.to_owned(),
                ]
                .into_iter()
                .map(|value| Some(CellValue::Text(value)))
                .collect()
            })
            .collect();
        ViewSpec {
            root: ComponentSpec::Table(TableSpec {
                key: ComponentKey::from("picture.cut_candidates"),
                columns: columns.into_iter().map(str::to_owned).collect(),
                rows,
                selection: None,
                visual: ComponentVisualState::default(),
                a11y: A11ySpec {
                    label: Some("Picture cut candidates".to_owned()),
                    ..A11ySpec::default()
                },
            }),
        }
    }
}

fn pts_text(pts: MediaTime) -> String {
    let clock = pts.base();
    format!(
        "{} @ {}/{} s",
        pts.value(),
        clock.numerator(),
        clock.denominator()
    )
}

impl CutReview {
    /// Read one bounded page of candidates in a half-open project-sample
    /// viewport. The offset is relative to filtered rows, not scan order.
    ///
    /// # Errors
    /// Stale project, edition or seek, or an invalid viewport.
    pub fn review_page(
        &self,
        controller: &ProjectController,
        epoch: u64,
        viewport: &Range<i64>,
        offset: usize,
    ) -> Result<CutReviewPage, CutError> {
        self.check_current(controller, epoch)?;
        if viewport.is_empty() {
            return Err(CutError::Unknown);
        }
        let mut rows = Vec::new();
        let mut total = 0;
        for (&pts, &index) in &self.by_pts {
            let evidence = self.proposals[index];
            if viewport.contains(&evidence.sample) {
                if total >= offset && rows.len() < CutReviewPage::MAX_ROWS {
                    rows.push(CutCandidateRow {
                        key: CutCandidateKey {
                            review: self.id,
                            pts,
                        },
                        evidence,
                    });
                }
                total += 1;
            }
        }
        Ok(CutReviewPage {
            rows,
            total,
            project_rate: self.rate,
        })
    }

    /// Adopt only the captured rows, in one undoable project command.
    ///
    /// # Errors
    /// Stale review/row, changed project/edition/seek, empty or invalid selection.
    pub fn accept_candidates(
        &self,
        controller: &mut ProjectController,
        epoch: u64,
        keys: &[CutCandidateKey],
    ) -> Result<ProjectRevision, CutError> {
        self.check_current(controller, epoch)?;
        if keys.iter().any(|key| key.review != self.id) {
            return Err(CutError::Stale);
        }
        if keys.is_empty() || keys.len() > self.by_pts.len() {
            return Err(CutError::Selection);
        }
        let indices = keys
            .iter()
            .map(|key| {
                self.by_pts
                    .get(&key.pts)
                    .copied()
                    .ok_or(CutError::Selection)
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.accept(controller, epoch, &indices)
    }
}
