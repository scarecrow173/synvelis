//! Prepared count-in / metronome. Only the final monitor output gets a cue.
//! The SPSC packet owns bounded slices of the voice, not a clock or a decoder.
use std::ops::Range;
use std::sync::atomic::Ordering;

use super::{MonitorRtControl, MonitorRtControlError, MonitorRtSchedule, MonitorRtSegment};
use synvelis_project::{MusicalTick, TempoMapData, TickTimeMapping};

const EVENT_BUDGET: usize = 65_536;
const VOICES: usize = 16;
const VOICE_LENGTH: u8 = 128;

/// A click refusal never silently supplies an assumed meter, output or tempo.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum CueError {
    /// Missing meter or a meter other than 4/4.
    Meter,
    /// No negotiated output, or output rate mismatch.
    Output,
    /// Invalid map, tick window or frame conversion.
    Timing,
    /// More events or concurrent pulses than fit the preparation budget.
    Capacity,
    /// Reusing a session before a seek / device restart, or no active plan.
    Epoch,
    /// A malformed or full route queue; the click must be re-armed.
    Queue(MonitorRtControlError),
}

/// One media-clock beat. Negative frames are valid during a count-in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CueEvent {
    /// First sample of the click.
    pub frame: i64,
    /// True only on the first beat of the bar.
    pub accent: bool,
}

/// An immutable, explicitly selected count-in or performance range, with
/// one stored event per beat, never one per iteration.
#[derive(Debug)]
pub struct CuePlan {
    epoch: u64,
    tempo_revision: u64,
    rate: u32,
    window: Range<i64>,
    events: Vec<CueEvent>,
    voice_ends: Vec<i64>,
}

impl CuePlan {
    /// Freeze a half-open tick interval off the callback, including tempo changes.
    /// Use a strictly newer nonzero epoch on seek, tempo edit or output restart.
    ///
    /// # Errors
    /// Rejects ambiguous meters, unsupported output, overflow and unbounded work.
    pub fn prepare(
        epoch: u64,
        map: &TempoMapData,
        rate: u32,
        ticks: Range<MusicalTick>,
    ) -> Result<Self, CueError> {
        Self::prepare_selected(epoch, map, rate, ticks.clone(), &[ticks])
    }

    /// Freeze a continuous transport window with only selected cue regions.
    /// This allows a callback to cross count-in/playback boundaries without
    /// filling inactive regions or requiring equal callback partitions.
    ///
    /// # Errors
    /// Same as [`Self::prepare`]; regions must be ordered disjoint, within
    /// the transport window and contain at most eight intervals.
    pub fn prepare_selected(
        epoch: u64,
        map: &TempoMapData,
        rate: u32,
        ticks: Range<MusicalTick>,
        audible: &[Range<MusicalTick>],
    ) -> Result<Self, CueError> {
        if audible.is_empty() || audible.len() > 8 {
            return Err(CueError::Timing);
        }
        if epoch == 0 {
            return Err(CueError::Epoch);
        }
        if rate == 0 {
            return Err(CueError::Output);
        }
        if map.signature_events.is_empty()
            || !map.signature_events.iter().any(|e| e.tick == 0)
            || map
                .signature_events
                .iter()
                .any(|e| (e.numerator, e.denominator) != (4, 4))
        {
            return Err(CueError::Meter);
        }
        if ticks.is_empty() || !map.tempo_events.iter().any(|e| e.tick == 0) {
            return Err(CueError::Timing);
        }
        let mapper = TickTimeMapping::new(map).map_err(|_| CueError::Timing)?;
        let media = |t| {
            mapper
                .tick_to_media(t, 1, rate)
                .map(|v| v.value())
                .map_err(|_| CueError::Timing)
        };
        let window = media(ticks.start)?..media(ticks.end)?;
        if window.is_empty() {
            return Err(CueError::Timing);
        }
        let ppqn = i128::from(map.ppqn);
        let mut events: Vec<CueEvent> = Vec::new();
        let mut voice_ends = Vec::new();
        let mut last = ticks.start;
        for region in audible {
            if region.is_empty() || region.start < last || region.end > ticks.end {
                return Err(CueError::Timing);
            }
            last = region.end;
        }
        // Count-in and performance can meet in the middle of a pulse. There
        // is no mute transition at a touching tick boundary, so compile the
        // union before stamping pulse ends. Keep every genuine gap.
        let mut regions = audible.iter().cloned().peekable();
        while let Some(mut region) = regions.next() {
            while let Some(next) = regions.next_if(|next| next.start == region.end) {
                region.end = next.end;
            }
            let voice_end = media(region.end)?;
            let mut beat = -(-i128::from(region.start.value())).div_euclid(ppqn);
            while beat * ppqn < i128::from(region.end.value()) {
                if events.len() == EVENT_BUDGET {
                    return Err(CueError::Capacity);
                }
                let tick = i64::try_from(beat * ppqn).map_err(|_| CueError::Timing)?;
                let frame = media(MusicalTick::new(tick))?;
                if !window.contains(&frame)
                    || frame >= voice_end
                    || events.last().is_some_and(|e| e.frame >= frame)
                {
                    return Err(CueError::Timing);
                }
                events.push(CueEvent {
                    frame,
                    accent: beat.rem_euclid(4) == 0,
                });
                voice_ends.push(voice_end);
                beat += 1;
            }
        }
        Ok(Self {
            epoch,
            tempo_revision: map.revision,
            rate,
            window,
            events,
            voice_ends,
        })
    }

    /// Compiled beat positions, before any repeat.
    #[must_use]
    pub fn events(&self) -> &[CueEvent] {
        &self.events
    }

    /// Recorded tempo revision for comparison at adoption.
    #[must_use]
    pub const fn tempo_revision(&self) -> u64 {
        self.tempo_revision
    }

    /// Start at an exact media frame; a seek must never replay a voice's tail.
    ///
    /// # Errors
    /// Refuses stale epochs and mismatching device rates or map revisions.
    pub fn start(
        self,
        start: i64,
        repeat: bool,
        revision: u64,
        output_rate: Option<u32>,
    ) -> Result<CuePlayback, CueError> {
        let repeat_start = repeat.then_some(self.window.start);
        self.start_with_repeat(start, repeat_start, revision, output_rate)
    }

    /// Start with one continuous approach and then repeat from the declared
    /// loop origin. The approach and first loop pass share one cue epoch;
    /// pulses from before the repeat origin never replay on later laps.
    ///
    /// # Errors
    /// As in [`Self::start`], including an origin outside the prepared window.
    pub fn start_repeating_from(
        self,
        start: i64,
        repeat_start: i64,
        revision: u64,
        output_rate: Option<u32>,
    ) -> Result<CuePlayback, CueError> {
        self.start_with_repeat(start, Some(repeat_start), revision, output_rate)
    }

    fn start_with_repeat(
        self,
        start: i64,
        repeat_start: Option<i64>,
        revision: u64,
        output_rate: Option<u32>,
    ) -> Result<CuePlayback, CueError> {
        if output_rate != Some(self.rate) {
            return Err(CueError::Output);
        }
        if revision != self.tempo_revision {
            return Err(CueError::Epoch);
        }
        if !self.window.contains(&start)
            || repeat_start.is_some_and(|frame| !self.window.contains(&frame))
        {
            return Err(CueError::Timing);
        }
        Ok(CuePlayback {
            plan: self,
            next: start,
            first: start,
            repeat_start,
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    offset: u32,
    phase: u8,
    count: u8,
    accent: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct CueBlock {
    pub(super) epoch: u64,
    len: usize,
    voices: [Voice; VOICES],
}

impl CueBlock {
    pub(super) fn mix(&self, output: &mut [f32]) {
        for voice in &self.voices[..self.len] {
            let start = voice.offset as usize;
            let samples = &mut output[start..start + usize::from(voice.count)];
            let (period, level) = if voice.accent {
                (12, 0.125)
            } else {
                (20, 0.0625)
            };
            for (frame, sample) in (voice.phase..).zip(samples) {
                let amp = level * f32::from(VOICE_LENGTH - frame) / f32::from(VOICE_LENGTH);
                *sample += if frame % period < period / 2 {
                    amp
                } else {
                    -amp
                };
            }
        }
    }

    fn append(
        &mut self,
        start: i64,
        end: i64,
        first: i64,
        offset: u32,
        events: &[CueEvent],
        voice_ends: &[i64],
    ) -> Result<(), CueError> {
        let lower = start.saturating_sub(i64::from(VOICE_LENGTH) - 1).max(first);
        let index = events.partition_point(|event| event.frame < lower);
        for (event, voice_end) in events[index..]
            .iter()
            .zip(&voice_ends[index..])
            .take_while(|(event, _)| event.frame < end)
        {
            let begin = event.frame.max(start);
            let voice_end = end.min(*voice_end);
            if begin >= voice_end {
                continue;
            }
            let phase = u8::try_from(begin - event.frame).map_err(|_| CueError::Timing)?;
            let count = u8::try_from(voice_end - begin)
                .unwrap_or(u8::MAX)
                .min(VOICE_LENGTH - phase);
            let offset = offset
                .checked_add(u32::try_from(begin - start).map_err(|_| CueError::Timing)?)
                .ok_or(CueError::Timing)?;
            *self.voices.get_mut(self.len).ok_or(CueError::Capacity)? = Voice {
                offset,
                phase,
                count,
                accent: event.accent,
            };
            self.len += 1;
        }
        Ok(())
    }
}

/// Non-RT producer cursor; only a successful submission advances the clock.
#[derive(Debug)]
pub struct CuePlayback {
    plan: CuePlan,
    next: i64,
    first: i64,
    repeat_start: Option<i64>,
}

impl CuePlayback {
    fn block(&mut self, frames: u32) -> Result<CueBlock, CueError> {
        let mut block = CueBlock {
            epoch: self.plan.epoch,
            ..CueBlock::default()
        };
        let (mut start, mut first, mut offset) = (self.next, self.first, 0_u32);
        // Only audible pulse slices spend packet slots. Each whole repeat
        // lap with events inside the repeat region appends at least one
        // slice; intro-only events do not prevent constant-time silent laps.
        while offset < frames {
            if start == self.plan.window.end {
                let Some(repeat_start) = self.repeat_start else {
                    break;
                };
                start = repeat_start;
                first = start;
                if self
                    .plan
                    .events
                    .last()
                    .is_none_or(|event| event.frame < start)
                {
                    // Skip complete silent laps in O(1). At an exact boundary,
                    // retain window.end for adjacent-plan continuation.
                    let width = self.plan.window.end.abs_diff(start);
                    let last = (u64::from(frames - offset) - 1) % width + 1;
                    start = start.checked_add_unsigned(last).ok_or(CueError::Timing)?;
                    break;
                }
            }
            let end = start
                .saturating_add(i64::from(frames - offset))
                .min(self.plan.window.end);
            block.append(
                start,
                end,
                first,
                offset,
                &self.plan.events,
                &self.plan.voice_ends,
            )?;
            offset += u32::try_from(end - start).map_err(|_| CueError::Timing)?;
            start = end;
        }
        (self.next, self.first) = (start, first);
        Ok(block)
    }

    /// Add only to the detached monitor tap in a headless run report.
    /// In particular neither source input nor the export/master tap is borrowed mutably.
    ///
    /// # Errors
    /// Invalid monitor shape or an over-budget pulse block; no mix on error.
    pub fn mix_monitor(
        &mut self,
        report: &mut crate::monitor_engine::MonitorRunReport,
    ) -> Result<(), CueError> {
        let frames = u32::try_from(report.frames).map_err(|_| CueError::Capacity)?;
        if frames == 0
            || report.monitor.is_empty()
            || report.monitor.iter().any(|v| v.len() != frames as usize)
        {
            return Err(CueError::Output);
        }
        let block = self.block(frames)?;
        for channel in &mut report.monitor {
            block.mix(channel);
        }
        Ok(())
    }
}

impl MonitorRtControl {
    /// Retire previous queued pulses before the next callback; routes remain queued.
    pub fn stop_click(&mut self) {
        self.status.cue_epoch.store(0, Ordering::Release);
        self.playback = None;
    }

    /// Adopt a prepared transport cursor at a new epoch. No decoding happens on RT.
    ///
    /// # Errors
    /// Rejects an old epoch or another sample rate.
    pub fn arm_click(&mut self, click: CuePlayback) -> Result<(), CueError> {
        let epoch = click.plan.epoch;
        if epoch <= self.last_epoch {
            return Err(CueError::Epoch);
        }
        if click.plan.rate != self.rate {
            return Err(CueError::Output);
        }
        self.last_epoch = epoch;
        self.playback = Some(click);
        self.status.cue_epoch.store(epoch, Ordering::Release);
        Ok(())
    }

    /// Continue the same epoch with a newly prepared adjacent region.
    /// Already queued packets stay valid; a seek/restart must instead
    /// call [`Self::stop_click`] and [`Self::arm_click`].
    ///
    /// # Errors
    /// The active epoch, tempo, sample rate or exact next frame did not match.
    pub fn continue_click(&mut self, click: CuePlayback) -> Result<(), CueError> {
        if self.playback.as_ref().is_none_or(|current| {
            current.plan.epoch != click.plan.epoch
                || current.plan.rate != click.plan.rate
                || current.plan.tempo_revision != click.plan.tempo_revision
                || current.next != click.first
        }) {
            return Err(CueError::Epoch);
        }
        self.playback = Some(click);
        Ok(())
    }

    /// Submit the next click slice and route as **one** bounded packet.
    /// A full/invalid packet retires the click instead of drifting by one block.
    ///
    /// # Errors
    /// Missing active epoch, schedule faults, pulse or channel exhaustion.
    pub fn push_click_tile(
        &mut self,
        sequence: u64,
        frames: u32,
        segments: &[MonitorRtSegment],
    ) -> Result<(), CueError> {
        let result = (|| {
            let schedule =
                MonitorRtSchedule::tile(sequence, frames, segments, self.max_block_frames)
                    .map_err(|err| CueError::Queue(MonitorRtControlError::InvalidSchedule(err)))?;
            let cue = self
                .playback
                .as_mut()
                .ok_or(CueError::Epoch)?
                .block(frames)?;
            self.enqueue(schedule, cue).map_err(CueError::Queue)
        })();
        if result.is_err() {
            self.stop_click();
        }
        result
    }
}
