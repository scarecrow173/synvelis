//! Callback-side live-input driver for graph input boundaries
//! (synvelis#954, VCS-W06 remainder).
//!
//! [`crate::routing_lower::lower_semantic_with_inputs`] emits each
//! declared [`crate::routing_lower::SemanticInput`] as a
//! processor-less `NodeKind::Source` whose audio output lands in
//! `PreparedPlan::inputs`; the non-RT control half vends the
//! generation-scoped [`crate::routing_lower::LiveInputBinding`]s and
//! the callback owner feeds them here. [`RoutingInputDriver`] borrows
//! the [`RoutingRt`] half, pulls each bound feed once per callback
//! block through [`RoutingRt::input_writer`], then runs
//! [`RoutingRt::process`] — the same order the runtime's sequence
//! stamping requires.
//!
//! Feeds are caller-supplied: the recording/capture pipeline
//! (`synvelis-recording`'s `InputSession`) is a separate take-recording
//! path — arm state, monitor state, callback queue — not a per-block
//! PCM source, so this seam takes a dedicated [`InputPcmFeed`] contract
//! a device-backed feed can implement later without touching the graph
//! or the driver.

use ruviform_audio::typed::ProcessError;
use ruviform_graph::PortId;

use crate::routing_engine::RoutingRt;

/// Per-input PCM source pulled on the callback thread — one
/// [`Self::begin_block`] + one [`Self::pull_channel`] per channel per
/// callback block.
///
/// **RT contract:** implementations must not allocate, block, lock or
/// perform I/O inside these methods, and [`Self::pull_channel`] must
/// fill `dst` completely — emit silence on underrun. An unwritten
/// boundary slot is an uninitialized-read fault upstream, never stale
/// audio. The trait requires `Send` so a bound feed can move onto the
/// single callback thread with the driver.
pub trait InputPcmFeed: Send {
    /// Starts one callback block of `frames` frames — called once per
    /// bound input per block, after the boundary slot is stamped and
    /// before any [`Self::pull_channel`]. The feed owns its stream
    /// position: this is where a file cursor advances or a device
    /// ring's read base is captured.
    fn begin_block(&mut self, frames: usize);

    /// Writes channel `channel`'s samples for the current block into
    /// `dst` — `dst.len()` is the block's frame count. Called once
    /// per logical channel in ascending order.
    fn pull_channel(&mut self, channel: usize, dst: &mut [f32]);
}

/// One declared input's callback-side binding: the boundary port to
/// feed plus its PCM source. Construct from a published plan's
/// [`LiveInputBinding::out_port`](crate::routing_lower::LiveInputBinding::out_port)
/// — ports are generation-scoped, so rebind after every publish.
pub struct BoundInputFeed {
    port: PortId,
    feed: Box<dyn InputPcmFeed>,
}

impl BoundInputFeed {
    /// Binds `port` (a
    /// [`LiveInputBinding::out_port`](crate::routing_lower::LiveInputBinding::out_port)
    /// of the active plan) to `feed`.
    #[must_use]
    pub fn new(port: PortId, feed: impl InputPcmFeed + 'static) -> Self {
        Self {
            port,
            feed: Box::new(feed),
        }
    }
}

/// Drives the declared graph inputs on the callback thread.
///
/// Borrows the [`RoutingRt`] half for its lifetime — the caller keeps
/// boundary output draining through [`Self::rt`]. Each
/// [`Self::process_block`] stamps every bound boundary slot through
/// [`RoutingRt::input_writer`] (feeds pull per the [`InputPcmFeed`]
/// contract), then processes the block. A port absent from the active
/// plan's `PreparedPlan::inputs` — e.g. a stale binding after a
/// republish — is skipped rather than faulted; re-vend bindings from
/// the control half after every publish.
pub struct RoutingInputDriver<'a> {
    rt: &'a mut RoutingRt,
    feeds: Vec<BoundInputFeed>,
}

impl<'a> RoutingInputDriver<'a> {
    /// Borrows `rt` and binds `feeds` in declaration order — the same
    /// order the control half vendored them.
    #[must_use]
    pub fn new(rt: &'a mut RoutingRt, feeds: Vec<BoundInputFeed>) -> Self {
        Self { rt, feeds }
    }

    /// Feeds every bound input, then processes `frames`. `frames`
    /// must not exceed the engine block size — the same bound
    /// [`RoutingRt::process`] enforces.
    ///
    /// # Errors
    /// [`ProcessError`] from [`RoutingRt::process`].
    pub fn process_block(&mut self, frames: usize) -> Result<(), ProcessError> {
        for bound in &mut self.feeds {
            let Some(mut slot) = self.rt.input_writer(bound.port, frames) else {
                continue;
            };
            bound.feed.begin_block(frames);
            for channel in 0..usize::from(slot.channels) {
                let Some(dst) = slot.data.channel_mut(channel) else {
                    continue;
                };
                let n = frames.min(dst.len());
                bound.feed.pull_channel(channel, &mut dst[..n]);
            }
        }
        self.rt.process(frames)
    }

    /// Shared RT access — boundary output draining and status reads
    /// while the driver holds the mutable borrow.
    #[must_use]
    pub fn rt(&self) -> &RoutingRt {
        self.rt
    }
}
