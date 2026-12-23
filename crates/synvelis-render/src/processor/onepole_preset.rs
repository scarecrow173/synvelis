//! Stable first-party `OnePole` preset. Only a newly restored, never-processed
//! instance can be captured here; this is not a continuation checkpoint.
use super::OnePoleProc;
use synvelis_project::PluginRef;

/// First-party preset for an initially silent mono/stereo processing graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnePoleFrameZero {
    rate: u32,
    channels: u8,
    coefficient_bits: u32,
    latency: u32,
}

const PREFIX: &[u8] = b"org.synvelis.builtin.onepole\x001.0.0\0";
const BODY: usize = 1 + 8 + 4 + 1 + 4 + 4;

impl OnePoleFrameZero {
    /// Stable descriptor and capability revision for use with a resolved routing binding.
    #[must_use]
    pub fn plugin_ref() -> PluginRef {
        PluginRef {
            descriptor: "org.synvelis.builtin.onepole".into(),
            version: "1.0.0".into(),
            capability_revision: 1,
        }
    }

    /// Create a version-one preset with zero IIR and delay history at absolute project frame zero.
    /// The coefficient is stored by its IEEE-754 bits, not decimal text.
    ///
    /// # Errors
    /// Refuses unsupported geometry, a non-finite or unstable pole, and an oversized delay line.
    pub fn new(
        rate: u32,
        channels: u8,
        coefficient: f32,
        latency: u32,
    ) -> Result<Self, &'static str> {
        if rate == 0
            || !matches!(channels, 1 | 2)
            || !coefficient.is_finite()
            || coefficient.abs() >= 1.0
            || latency > 65_536
        {
            return Err("unsupported OnePole rate, layout, coefficient or latency");
        }
        Ok(Self {
            rate,
            channels,
            coefficient_bits: coefficient.to_bits(),
            latency,
        })
    }

    pub(crate) fn geometry(self) -> (u32, u8) {
        (self.rate, self.channels)
    }

    /// Fixed byte layout after the NUL-terminated descriptor and version:
    /// schema 1 (u8), absolute origin 0 (u64 LE), rate (u32 LE), layout
    /// (1=mono, 2=stereo), coefficient (f32 bits LE), latency (u32 LE).
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        let mut b = Vec::with_capacity(PREFIX.len() + BODY);
        b.extend_from_slice(PREFIX);
        b.push(1);
        b.extend_from_slice(&0_u64.to_le_bytes());
        b.extend_from_slice(&self.rate.to_le_bytes());
        b.push(self.channels);
        b.extend_from_slice(&self.coefficient_bits.to_le_bytes());
        b.extend_from_slice(&self.latency.to_le_bytes());
        b
    }

    /// Decode only canonical v1 frame-zero settings; no implicit conversions.
    ///
    /// # Errors
    /// Rejects a different ID/version, nonzero origin, invalid geometry,
    /// truncation, extra bytes or an unsupported coefficient or delay.
    pub fn decode(blob: &[u8]) -> Result<Self, &'static str> {
        let body: &[u8; BODY] = blob
            .strip_prefix(PREFIX)
            .and_then(|b| b.try_into().ok())
            .ok_or("unknown or malformed OnePole preset")?;
        if body[0] != 1 || body[1..9] != [0; 8] {
            return Err("unknown OnePole schema or nonzero origin");
        }
        let u32_at =
            |n: usize| u32::from_le_bytes([body[n], body[n + 1], body[n + 2], body[n + 3]]);
        Self::new(u32_at(9), body[13], f32::from_bits(u32_at(14)), u32_at(18))
    }

    pub(crate) fn instantiate(self) -> FreshOnePole {
        FreshOnePole {
            rate: self.rate,
            dsp: OnePoleProc::new(
                f32::from_bits(self.coefficient_bits),
                self.latency,
                usize::from(self.channels),
            ),
        }
    }
}

// This typestate has no process method. It is consumed when the graph takes the processor.
pub(crate) struct FreshOnePole {
    rate: u32,
    dsp: OnePoleProc,
}

impl FreshOnePole {
    pub(crate) fn settings(&self) -> Result<OnePoleFrameZero, &'static str> {
        let d = &self.dsp;
        let channels = u8::try_from(d.state.len()).map_err(|_| "OnePole channel count")?;
        if d.state.iter().any(|v| v.to_bits() != 0)
            || d.cursor.len() != d.state.len()
            || d.cursor.iter().any(|v| *v != 0)
            || d.line.len() != d.state.len()
            || d.line
                .iter()
                .any(|l| l.len() != d.latency as usize || l.iter().any(|v| v.to_bits() != 0))
        {
            return Err("OnePole is not at its initial frame");
        }
        OnePoleFrameZero::new(self.rate, channels, d.a, d.latency)
    }
    pub(crate) fn into_dsp(self) -> OnePoleProc {
        self.dsp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v1_is_a_canonical_frame_zero_preset_not_a_runtime_checkpoint() {
        let p = OnePoleFrameZero::new(48_000, 2, -0.25, 3).unwrap();
        let bytes = p.encode();
        assert_eq!(OnePoleFrameZero::decode(&bytes), Ok(p));
        assert_eq!(p.instantiate().settings(), Ok(p));
        for offset in [
            0,
            PREFIX.len() - 2,
            PREFIX.len(),
            PREFIX.len() + 1,
            PREFIX.len() + 13,
        ] {
            let mut bad = bytes.clone();
            bad[offset] = 0xff;
            assert!(OnePoleFrameZero::decode(&bad).is_err());
        }
        assert!(OnePoleFrameZero::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut extra = bytes;
        extra.push(0);
        assert!(OnePoleFrameZero::decode(&extra).is_err());
        for invalid in [f32::NAN, f32::INFINITY, 1.0, -1.0] {
            assert!(OnePoleFrameZero::new(48_000, 2, invalid, 2).is_err());
        }
        assert!(OnePoleFrameZero::new(0, 2, 0.0, 0).is_err());
        assert!(OnePoleFrameZero::new(48_000, 3, 0.0, 0).is_err());
        assert!(OnePoleFrameZero::new(48_000, 2, 0.0, u32::MAX).is_err());
    }
}
