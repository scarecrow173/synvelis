//! Synvelis product policy for the terminal device-output non-finite seam.
//!
//! Ruviform owns the reusable scan/apply, output cursor, counters, bounded
//! notification ring, and typed-graph processor. Synvelis owns only the
//! product meaning: realtime device output uses `Replace` with positive
//! zero by default, substituted or rejected output is diagnostic evidence
//! rather than successfully observed program audio, and changing the policy
//! is a non-RT graph reconfiguration.

use ruviform_audio::{DEFAULT_NONFINITE_NOTIFICATION_CAPACITY, TerminalNonFiniteConfig};
use ruviform_audio_core::NonFinitePolicy;

/// Synvelis' default terminal device-output non-finite policy.
///
/// Positive zero preserves IEEE-754 sign semantics for the substitute
/// (`+0.0`), keeps finite adjacent samples unchanged, and preserves the
/// output frame count and playback position. The capacity is fixed before
/// RT starts; when the bounded ring is full, upstream drops newer event
/// records and counts that loss in `dropped_notifications`.
#[must_use]
pub fn product_terminal_nonfinite_config() -> TerminalNonFiniteConfig {
    TerminalNonFiniteConfig {
        policy: NonFinitePolicy::Replace,
        replacement: 0.0,
        notification_capacity: DEFAULT_NONFINITE_NOTIFICATION_CAPACITY,
    }
}
