//! Apply a verified loudness comparison to a detached monitor buffer only.
//! Physical device gain and output ceiling are independent responsibilities.
use super::MonitorRunReport;
use synvelis_project::variant::{
    CompareSide,
    match_audition::{AuditionMonitor, MatchKey, MatchProof, MatchRequest, PreparedMatch},
};

const RAMP: u32 = 128;

struct Gain {
    key: MatchKey,
    side: CompareSide,
    from: f64,
    target: f64,
    frames: u64,
}

impl Gain {
    fn at(&self, frame: u64) -> f64 {
        let phase = u32::try_from(frame).unwrap_or(RAMP).min(RAMP);
        let weight = f64::from(phase) / f64::from(RAMP);
        self.from * (1.0 - weight) + self.target * weight
    }

    /// Refuse the whole block before writing any channel.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the detached monitor is f32; finite PCM is only attenuated by [0,1]"
    )]
    fn process(
        &mut self,
        key: &MatchKey,
        side: CompareSide,
        start: u64,
        report: &mut MonitorRunReport,
    ) -> bool {
        if self.key != *key
            || side != self.side
            || key.window.start.and_then(|v| v.checked_add(self.frames)) != Some(start)
        {
            return false;
        }
        let Some(end) = self.frames.checked_add(report.frames) else {
            return false;
        };
        if report.frames == 0
            || end > key.window.frames as u64
            || report.monitor.len() != key.window.layout.channels() as usize
            || report.monitor.iter().any(|plane| {
                plane.len() as u64 != report.frames || plane.iter().any(|x| !x.is_finite())
            })
        {
            return false;
        }
        for channel in &mut report.monitor {
            for (sample, frame) in channel.iter_mut().zip(self.frames + 1..=end) {
                *sample = (f64::from(*sample) * self.at(frame)) as f32;
            }
        }
        self.frames = end;
        true
    }
}

/// One monitor per view. A late result cannot select a different view's gain.
#[derive(Default)]
pub struct MatchedAudition {
    selector: AuditionMonitor,
    gain: Option<Gain>,
}

impl MatchedAudition {
    /// Begin measuring without applying an unverified or default gain.
    pub fn request(&mut self, key: MatchKey, side: CompareSide) -> MatchRequest {
        self.selector.request(key, side)
    }
    /// A pending request is not proof of active monitoring.
    #[must_use]
    pub const fn pending(&self) -> bool {
        self.selector.pending()
    }

    /// Acknowledge only after writing the first actual monitor block.
    /// A false result leaves PCM and any previously accepted monitor intact.
    pub fn apply(
        &mut self,
        prepared: PreparedMatch,
        live: &MatchKey,
        side: CompareSide,
        start: u64,
        report: &mut MonitorRunReport,
    ) -> bool {
        self.selector.apply(prepared, live, |selected, db| {
            if selected != side || !db.is_finite() || db > 0.0 {
                return false;
            }
            let from = self.gain.as_ref().map_or(1.0, |old| old.at(old.frames));
            let mut next = Gain {
                key: live.clone(),
                side,
                from,
                target: 10_f64.powf(db / 20.),
                frames: 0,
            };
            if !next.process(live, side, start, report) {
                return false;
            }
            self.gain = Some(next);
            true
        })
    }
    /// Continue in order; no implicit seeking, repeated frames or stale evidence.
    pub fn next_block(
        &mut self,
        live: &MatchKey,
        side: CompareSide,
        start: u64,
        report: &mut MonitorRunReport,
    ) -> bool {
        self.gain
            .as_mut()
            .is_some_and(|gain| gain.process(live, side, start, report))
    }
    /// Pending work only. Already acknowledged material is unchanged.
    pub fn cancel(&mut self) {
        self.selector.cancel();
    }
    /// Retire the current gain and pending work when playback stops.
    pub fn stop(&mut self) {
        self.selector.stop();
        self.gain = None;
    }
    /// Never reveal a blind choice before the user's answer.
    #[must_use]
    pub fn reveal(&self, answer_final: bool) -> Option<(CompareSide, &MatchProof)> {
        self.selector.reveal(false, answer_final)
    }
}
