//! Direct audio-clip loops. Decode one verified period before publishing;
//! never decode, seek, allocate or wait in the graph callback.
use std::num::NonZeroU64;

use ruviform_media_reader::{Prefetch, RequestedRange, SourceFrame};

use crate::resolver::PreparedClip;

const CACHE_BYTES: usize = 128 * 1024 * 1024;

/// Exact source period and the phase at the first non-negative engine frame.
/// Values are derived from a validated nonempty project source range.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct LoopWindow {
    start: u64,
    len: NonZeroU64,
    phase: u64,
}

impl LoopWindow {
    pub(crate) fn new(start: i64, end: i64, removed: u64) -> Option<Self> {
        let start = u64::try_from(start).ok()?;
        let len = NonZeroU64::new(u64::try_from(end).ok()?.checked_sub(start)?)?;
        Some(Self {
            start,
            len,
            phase: removed % len,
        })
    }

    /// Index in the decoded period for an in-clip, non-negative local frame.
    /// Both summands are strictly below the signed project-frame bound.
    #[must_use]
    pub fn index(self, local: u64) -> u64 {
        (self.phase + local % self.len) % self.len
    }

    /// The single source interval to cache, not the playback duration.
    #[must_use]
    pub fn period(self) -> std::ops::Range<u64> {
        self.start..self.start + self.len.get()
    }

    /// Reject unknown, out-of-asset and oversized periods before allocation.
    /// The direct playback v1 budget is 128 MiB of planar f32 per period.
    #[must_use]
    pub fn cache_frames(self, declared: Option<u64>, channels: usize) -> Option<usize> {
        let frames = usize::try_from(self.len.get()).ok()?;
        let bytes = frames
            .checked_mul(channels)?
            .checked_mul(size_of::<f32>())?;
        (self.period().end <= declared? && (1..=CACHE_BYTES).contains(&bytes)).then_some(frames)
    }
}

pub(crate) struct LoopPcm {
    spec: LoopWindow,
    planes: Vec<Vec<f32>>,
}

impl LoopPcm {
    pub(crate) fn for_binding(
        binding: &crate::PlaybackBinding,
        clip: &mut PreparedClip,
    ) -> Result<Option<Self>, ruviform_graph::NodeId> {
        binding
            .loop_window
            .map(|period| Self::prepare(clip, period).ok_or(binding.node_id))
            .transpose()
    }

    /// Ruviform owns exact seek, fault handling and endpoint identity.
    /// Synvelis owns the permission interval and per-period cache budget.
    fn prepare(clip: &mut PreparedClip, spec: LoopWindow) -> Option<Self> {
        spec.cache_frames(
            clip.declared_frames.get().copied(),
            clip.canonical.layout.channels() as usize,
        )?;
        let planes = Prefetch::prepare_exact_planar(
            &mut clip.handle,
            &mut clip.producer,
            &mut clip.consumer,
            clip.canonical,
            RequestedRange {
                start: SourceFrame(spec.start),
                frames: spec.len.get(),
            },
            CACHE_BYTES,
        )
        .ok()?;
        Some(Self { spec, planes })
    }

    pub(crate) fn copy(&self, dst: &mut [Vec<f32>], done: usize, take: usize, local: u64) {
        // One modulus per span. Each iteration copies at least one frame.
        let first = usize::try_from(self.spec.index(local)).expect("index fits validated cache");
        for (buf, src) in dst.iter_mut().zip(&self.planes) {
            let mut at = first;
            let mut out = &mut buf[done..done + take];
            while !out.is_empty() {
                let chunk = out.len().min(src.len() - at);
                out[..chunk].copy_from_slice(&src[at..at + chunk]);
                out = &mut out[chunk..];
                at = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_period_before_allocating() {
        assert!(LoopWindow::new(10, 10, 0).is_none());
        assert!(LoopWindow::new(-1, 10, 0).is_none());
        let huge = LoopWindow::new(0, i64::MAX, u64::MAX).unwrap();
        assert_eq!(huge.cache_frames(Some(u64::MAX), 2), None);
        let period = LoopWindow::new(10, 13, 2).unwrap();
        assert_eq!(period.cache_frames(None, 2), None);
        assert_eq!(period.cache_frames(Some(12), 2), None);
        assert_eq!(period.cache_frames(Some(13), 2), Some(3));
        assert_eq!(period.index(u64::MAX), 2);
    }
}
