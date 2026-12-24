//! Instance-bound plugin tail evidence for strict offline export planning.
//!
//! These helpers do not query a plugin, select a render route, or authorize
//! publication. The render owner must sample the live control port and reread
//! it at the publication boundary. `ProcessResult` tail, PDC, and a user-chosen
//! truncation are not interchangeable with this declaration.

use std::fmt;
use std::time::{Duration, Instant};

use ruviform_audio_core::{AudioFormat, SampleRate};
use ruviform_audio_plugin_bridge::{OfflineHostMode, OfflinePluginAbi, OfflinePluginArtifact};
use ruviform_plugin_core::{DeclaredTail, PluginHandle, TailFact, TailSnapshot};
use synvelis_project::{ContentDigest, PluginRef, ProcessorId, RuntimeInstanceId};

mod l1;
pub use l1::{L1PluginTailError, L1PluginTailProof};

/// Host-owned identity of the exact running plugin and captured state.
///
/// Construct from the render owner's live connection and verified state,
/// not from a caller-supplied generation or an untrusted plugin reply.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginTailBinding {
    /// Product runtime owner. A new runtime may reuse numeric generations.
    pub runtime: RuntimeInstanceId,
    /// Product processor represented by this instance.
    pub processor: ProcessorId,
    /// The owner-allocated generation of the active binding and state.
    /// Rebinds, reactivation, state restore (even to identical bytes), and
    /// unobservable/overflowed changes retire the old generation.
    pub binding_generation: u64,
    /// Host-checked handle for this generation.
    pub handle: PluginHandle,
    /// Resolved plugin ID, version, and capability revision.
    pub plugin: PluginRef,
    /// Binary digest or explicit controlled-fixture revision.
    pub artifact: OfflinePluginArtifact,
    /// ABI through which this identity was activated.
    pub abi: OfflinePluginAbi,
    /// Existing L0 or L1 route; no fallback is implied.
    pub host_mode: OfflineHostMode,
    /// Digest of the state actually applied to this instance.
    pub state_digest: ContentDigest,
    /// Engine port geometry for which the response is valid.
    pub format: AudioFormat,
}

/// Classification of an adapter's stable declaration, not of rendered PCM.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginTailKind {
    /// Explicitly zero or a positive finite sample count.
    Finite(u64),
    /// No finite upper bound remains certified by the adapter.
    Infinite,
    /// No usable finite declaration, including a missing extension.
    Unavailable,
}

/// Why a declaration cannot contribute to a strict output bound.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginTailError {
    /// No adapter declaration is available.
    Unavailable,
    /// The declaration is not bounded.
    Infinite,
    /// The instance, artifact, state, route, or geometry is no longer the same.
    BindingChanged,
    /// The adapter generation, revision, or claim has changed or saturated.
    DeclarationStale,
    /// The declaration or combined inputs use different rate domains.
    RateMismatch,
    /// Publication revalidation was timestamped before the observation.
    ClockOrder,
    /// The caller's non-RT validity window has elapsed.
    Expired,
    /// The serial sum exceeds the representable bound.
    Overflow,
}

impl fmt::Display for PluginTailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match *self {
            Self::Unavailable => "plugin tail declaration unavailable",
            Self::Infinite => "plugin tail declaration is unbounded",
            Self::BindingChanged => "plugin tail binding changed",
            Self::DeclarationStale => "plugin tail declaration is stale",
            Self::RateMismatch => "plugin tail sample rate differs",
            Self::ClockOrder => "plugin tail observation is later than its recheck",
            Self::Expired => "plugin tail proof expired",
            Self::Overflow => "serial plugin tail exceeds the frame bound",
        })
    }
}

impl std::error::Error for PluginTailError {}

/// A control-side observation kept with an offline render recipe.
///
/// This type is not a serializable grant. Keep it with the connection lease.
/// A block result, a wall-clock replay, or an RF snapshot from another lease
/// cannot be used as the fresh control-side declaration.
#[derive(Clone, Debug)]
pub struct PluginTailProof {
    binding: PluginTailBinding,
    declaration: TailSnapshot,
    observed_at: Instant,
}

impl PluginTailProof {
    /// Package a genuine observation read by the owner of the live instance.
    ///
    /// An adapter snapshot that explicitly lacks the extension is retained as
    /// unavailable, distinct from zero. No-activation and stale responses
    /// cannot create a proof.
    ///
    /// # Errors
    /// Returns an error for unavailable/stale snapshots or a rate mismatch.
    pub fn observe(
        binding: PluginTailBinding,
        declaration: DeclaredTail,
        observed_at: Instant,
    ) -> Result<Self, PluginTailError> {
        if binding.binding_generation == u64::MAX {
            return Err(PluginTailError::DeclarationStale);
        }
        let declaration = checked_snapshot(declaration, binding.format.sample_rate)?;
        Ok(Self {
            binding,
            declaration,
            observed_at,
        })
    }

    /// The recorded declaration, which may be unavailable or unusable now.
    #[must_use]
    pub fn observed_kind(&self) -> PluginTailKind {
        match self.declaration.fact {
            TailFact::Zero => PluginTailKind::Finite(0),
            TailFact::Finite(frames) => PluginTailKind::Finite(u64::from(frames.get())),
            TailFact::Unbounded => PluginTailKind::Infinite,
            _ => PluginTailKind::Unavailable,
        }
    }

    /// Revalidate against a new owner-side read just before strict publication.
    ///
    /// The chosen maximum age is an exclusive deadline; a zero validity
    /// window does not allow reuse. Equality includes the original adapter
    /// generation, revision, rate, and fact even if an intervening change
    /// reverted to an equal-length tail.
    ///
    /// # Errors
    /// Distinguishes changed binding, stale/unavailable declarations, rate/
    /// clock/expiry failures, and an otherwise current but nonfinite tail.
    pub fn require_finite(
        &self,
        live: &PluginTailBinding,
        current: DeclaredTail,
        now: Instant,
        max_age: Duration,
    ) -> Result<FinitePluginTail, PluginTailError> {
        let frames = match self.require_current_kind(live, current, now, max_age)? {
            PluginTailKind::Finite(n) => n,
            PluginTailKind::Infinite => return Err(PluginTailError::Infinite),
            PluginTailKind::Unavailable => return Err(PluginTailError::Unavailable),
        };
        Ok(FinitePluginTail {
            frames,
            rate: live.format.sample_rate,
        })
    }

    // Compare the observation as a fact, without minting a usable bound.
    // A missing extension is a valid description for an explicit limit
    // receipt, but can never become FinitePluginTail.
    pub(crate) fn require_current_kind(
        &self,
        live: &PluginTailBinding,
        current: DeclaredTail,
        now: Instant,
        max_age: Duration,
    ) -> Result<PluginTailKind, PluginTailError> {
        if live != &self.binding {
            return Err(PluginTailError::BindingChanged);
        }
        require_current_at(self.observed_at, now, max_age)?;
        let snapshot = checked_snapshot(current, live.format.sample_rate)?;
        if snapshot != self.declaration {
            return Err(PluginTailError::DeclarationStale);
        }
        Ok(self.observed_kind())
    }
}

pub(crate) fn require_current_at(
    observed_at: Instant,
    now: Instant,
    max_age: Duration,
) -> Result<(), PluginTailError> {
    let age = now
        .checked_duration_since(observed_at)
        .ok_or(PluginTailError::ClockOrder)?;
    if age >= max_age {
        return Err(PluginTailError::Expired);
    }
    Ok(())
}

fn checked_snapshot(
    declared: DeclaredTail,
    expected_rate: SampleRate,
) -> Result<TailSnapshot, PluginTailError> {
    let snapshot = match declared {
        DeclaredTail::Snapshot(snapshot) => snapshot,
        DeclaredTail::Stale => return Err(PluginTailError::DeclarationStale),
        _ => return Err(PluginTailError::Unavailable),
    };
    if snapshot.generation == u64::MAX || snapshot.revision == u64::MAX {
        return Err(PluginTailError::DeclarationStale);
    }
    if snapshot.rate_hz.get() != expected_rate.get() {
        return Err(PluginTailError::RateMismatch);
    }
    Ok(snapshot)
}

/// Checked audible-tail frames at one rate. Do not use for PDC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FinitePluginTail {
    frames: u64,
    rate: SampleRate,
}

impl FinitePluginTail {
    /// Identity for a graph path that is known to contain no plugins.
    /// This does not stand for an absent declaration.
    #[must_use]
    pub const fn empty_at(rate: SampleRate) -> Self {
        Self { frames: 0, rate }
    }

    /// Audible-tail length. Processing latency is not included.
    #[must_use]
    pub const fn frames(self) -> u64 {
        self.frames
    }

    /// Serial stages add their tail lengths without wrapping.
    ///
    /// # Errors
    /// Returns a rate mismatch or integer overflow before a bound is minted.
    pub fn in_series(self, next: Self) -> Result<Self, PluginTailError> {
        self.require_same_rate(next)?;
        let frames = self
            .frames
            .checked_add(next.frames)
            .ok_or(PluginTailError::Overflow)?;
        Ok(Self {
            frames,
            rate: self.rate,
        })
    }

    /// Parallel paths contribute their largest tail length.
    ///
    /// # Errors
    /// Returns a rate mismatch before comparing the frame counts.
    pub fn in_parallel(self, other: Self) -> Result<Self, PluginTailError> {
        self.require_same_rate(other)?;
        Ok(Self {
            frames: self.frames.max(other.frames),
            rate: self.rate,
        })
    }

    fn require_same_rate(self, other: Self) -> Result<(), PluginTailError> {
        if self.rate == other.rate {
            Ok(())
        } else {
            Err(PluginTailError::RateMismatch)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_audio_core::{ChannelLayout, SampleFormat};
    use std::num::NonZeroU32;

    #[test]
    fn current_nonfinite_observation_is_never_a_finite_bound() {
        let rate = SampleRate::new(48_000).unwrap();
        let binding = PluginTailBinding {
            runtime: RuntimeInstanceId(11),
            processor: ProcessorId::new(3),
            binding_generation: 7,
            handle: PluginHandle::new(1, 8),
            plugin: PluginRef {
                descriptor: "fixture:tail".into(),
                version: "1".into(),
                capability_revision: 4,
            },
            artifact: OfflinePluginArtifact::FixtureVersion("fixture".into()),
            abi: OfflinePluginAbi::RuviformNative,
            host_mode: OfflineHostMode::L0,
            state_digest: ContentDigest::sha256(b"exact state"),
            format: AudioFormat {
                sample_rate: rate,
                layout: ChannelLayout::Stereo,
                sample_format: SampleFormat::F32,
            },
        };
        let now = Instant::now();
        let age = Duration::from_secs(2);
        for (fact, kind, strict_error) in [
            (
                TailFact::Unavailable,
                PluginTailKind::Unavailable,
                PluginTailError::Unavailable,
            ),
            (
                TailFact::Unbounded,
                PluginTailKind::Infinite,
                PluginTailError::Infinite,
            ),
        ] {
            let snapshot = TailSnapshot {
                generation: 1,
                revision: 2,
                rate_hz: NonZeroU32::new(rate.get()).unwrap(),
                fact,
            };
            let observed = DeclaredTail::Snapshot(snapshot);
            let proof = PluginTailProof::observe(binding.clone(), observed, now).unwrap();
            assert_eq!(
                proof.require_current_kind(&binding, observed, now, age),
                Ok(kind)
            );
            assert_eq!(
                proof.require_finite(&binding, observed, now, age),
                Err(strict_error)
            );
            let changed = DeclaredTail::Snapshot(TailSnapshot {
                revision: 3,
                ..snapshot
            });
            assert_eq!(
                proof.require_current_kind(&binding, changed, now, age),
                Err(PluginTailError::DeclarationStale)
            );
            let mut different = binding.clone();
            different.binding_generation += 1;
            assert_eq!(
                proof.require_current_kind(&different, observed, now, age),
                Err(PluginTailError::BindingChanged)
            );
            assert_eq!(
                proof.require_current_kind(&binding, observed, now + age, age),
                Err(PluginTailError::Expired)
            );
        }
    }
}
