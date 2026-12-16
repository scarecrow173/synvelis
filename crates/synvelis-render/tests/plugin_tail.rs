//! Independent fixture checks for declared tail arithmetic and freshness.

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_audio_plugin_bridge::{OfflineHostMode, OfflinePluginAbi, OfflinePluginArtifact};
use ruviform_plugin_core::{DeclaredTail, PluginHandle, ProcessorLatency, TailFact, TailSnapshot};
use synvelis_project::{ContentDigest, PluginRef, ProcessorId, RuntimeInstanceId};
use synvelis_render::plugin_tail::{
    FinitePluginTail, PluginTailBinding, PluginTailError, PluginTailKind, PluginTailProof,
};

const AGE: Duration = Duration::from_secs(5);

fn binding(hz: u32) -> PluginTailBinding {
    PluginTailBinding {
        runtime: RuntimeInstanceId(11),
        processor: ProcessorId::new(3),
        binding_generation: 7,
        handle: PluginHandle::new(1, 8),
        plugin: PluginRef {
            descriptor: "fixture:tail".into(),
            version: "1".into(),
            capability_revision: 4,
        },
        artifact: OfflinePluginArtifact::FixtureVersion("tail-fixture-v1".into()),
        abi: OfflinePluginAbi::RuviformNative,
        host_mode: OfflineHostMode::L0,
        state_digest: ContentDigest::sha256(b"exact state"),
        format: AudioFormat {
            sample_rate: SampleRate::new(hz).unwrap(),
            layout: ChannelLayout::Stereo,
            sample_format: SampleFormat::F32,
        },
    }
}

fn raw(fact: TailFact, hz: u32, generation: u64, revision: u64) -> DeclaredTail {
    DeclaredTail::Snapshot(TailSnapshot {
        generation,
        revision,
        rate_hz: NonZeroU32::new(hz).unwrap(),
        fact,
    })
}

fn finite(frames: u32, hz: u32) -> FinitePluginTail {
    let facts = raw(TailFact::Finite(NonZeroU32::new(frames).unwrap()), hz, 1, 2);
    let pin = binding(hz);
    let t = Instant::now();
    PluginTailProof::observe(pin.clone(), facts, t)
        .unwrap()
        .require_finite(&pin, facts, t, AGE)
        .unwrap()
}

#[test]
fn serial_parallel_and_pdc_have_distinct_contracts() {
    let serial = finite(2, 48_000).in_series(finite(3, 48_000)).unwrap();
    let mixed = serial.in_parallel(finite(4, 48_000)).unwrap();
    assert_eq!(serial.frames(), 5);
    assert_eq!(mixed.frames(), 5);
    assert_eq!(ProcessorLatency::Reported(7).with_pipeline(0), Some(7));
    assert_eq!(mixed.frames(), 5);
    assert_eq!(
        FinitePluginTail::empty_at(SampleRate::new(48_000).unwrap()).in_series(mixed),
        Ok(mixed)
    );
}

#[test]
fn rate_domains_are_not_summed_or_compared() {
    let a = finite(2, 48_000);
    let b = finite(3, 44_100);
    assert_eq!(a.in_series(b), Err(PluginTailError::RateMismatch));
    assert_eq!(a.in_parallel(b), Err(PluginTailError::RateMismatch));
    let t = Instant::now();
    assert_eq!(
        PluginTailProof::observe(binding(48_000), raw(TailFact::Zero, 44_100, 1, 2), t)
            .unwrap_err(),
        PluginTailError::RateMismatch
    );
}

#[test]
fn explicit_zero_is_not_unbounded_or_unavailable() {
    let pin = binding(48_000);
    let t = Instant::now();
    let no_declaration = DeclaredTail::Unavailable;
    assert_eq!(
        PluginTailProof::observe(pin.clone(), no_declaration, t).unwrap_err(),
        PluginTailError::Unavailable
    );
    for (fact, kind, expected) in [
        (
            TailFact::Unavailable,
            PluginTailKind::Unavailable,
            Err(PluginTailError::Unavailable),
        ),
        (
            TailFact::Unbounded,
            PluginTailKind::Infinite,
            Err(PluginTailError::Infinite),
        ),
        (TailFact::Zero, PluginTailKind::Finite(0), Ok(0)),
    ] {
        let actual = raw(fact, 48_000, 1, 2);
        let proof = PluginTailProof::observe(pin.clone(), actual, t).unwrap();
        assert_eq!(proof.observed_kind(), kind);
        assert_eq!(
            proof
                .require_finite(&pin, actual, t, AGE)
                .map(FinitePluginTail::frames),
            expected
        );
    }
}

#[test]
fn reactivation_or_report_drift_invalidates_even_same_length() {
    let pin = binding(48_000);
    let t = Instant::now();
    let stable = raw(TailFact::Zero, 48_000, 1, 2);
    let proof = PluginTailProof::observe(pin.clone(), stable, t).unwrap();
    for drift in [
        DeclaredTail::Stale,
        raw(TailFact::Zero, 48_000, 2, 2),
        raw(TailFact::Zero, 48_000, 1, 3),
        raw(TailFact::Zero, 48_000, 1, u64::MAX),
        raw(TailFact::Unbounded, 48_000, 1, 2),
    ] {
        assert_eq!(
            proof.require_finite(&pin, drift, t, AGE),
            Err(PluginTailError::DeclarationStale)
        );
    }
    assert_eq!(
        proof.require_finite(&pin, DeclaredTail::Unavailable, t, AGE),
        Err(PluginTailError::Unavailable)
    );
}

#[test]
fn revision_scope_checks_runtime_handle_state_artifact_and_route() {
    let pin = binding(48_000);
    let t = Instant::now();
    let stable = raw(TailFact::Zero, 48_000, 1, 2);
    let proof = PluginTailProof::observe(pin.clone(), stable, t).unwrap();
    let wrong = [
        PluginTailBinding {
            runtime: RuntimeInstanceId(12),
            ..pin.clone()
        },
        PluginTailBinding {
            processor: ProcessorId::new(5),
            ..pin.clone()
        },
        PluginTailBinding {
            binding_generation: 8,
            ..pin.clone()
        },
        PluginTailBinding {
            handle: PluginHandle::new(1, 9),
            ..pin.clone()
        },
        PluginTailBinding {
            state_digest: ContentDigest::sha256(b"changed state"),
            ..pin.clone()
        },
        PluginTailBinding {
            artifact: OfflinePluginArtifact::FixtureVersion("tail-fixture-v2".into()),
            ..pin.clone()
        },
        PluginTailBinding {
            abi: OfflinePluginAbi::Clap,
            ..pin.clone()
        },
        PluginTailBinding {
            host_mode: OfflineHostMode::L1,
            ..pin.clone()
        },
        PluginTailBinding {
            format: binding(44_100).format,
            ..pin.clone()
        },
        PluginTailBinding {
            plugin: PluginRef {
                capability_revision: 5,
                ..pin.plugin.clone()
            },
            ..pin.clone()
        },
    ];
    for other in wrong {
        assert_eq!(
            proof.require_finite(&other, stable, t, AGE),
            Err(PluginTailError::BindingChanged)
        );
    }
    assert_eq!(
        proof.require_finite(&pin, stable, t, AGE).unwrap().frames(),
        0
    );
}

#[test]
fn saturated_binding_cannot_mint_new_evidence() {
    let binding = PluginTailBinding {
        binding_generation: u64::MAX,
        ..binding(48_000)
    };
    let stable = raw(TailFact::Zero, 48_000, 1, 2);
    assert_eq!(
        PluginTailProof::observe(binding, stable, Instant::now()).unwrap_err(),
        PluginTailError::DeclarationStale,
    );
}

#[test]
fn time_boundary_and_inverted_clock_refuse() {
    let pin = binding(48_000);
    let stable = raw(TailFact::Zero, 48_000, 1, 2);
    let base = Instant::now();
    let observed = base + Duration::from_secs(1);
    let proof = PluginTailProof::observe(pin.clone(), stable, observed).unwrap();
    assert_eq!(
        proof.require_finite(&pin, stable, base, AGE),
        Err(PluginTailError::ClockOrder)
    );
    assert_eq!(
        proof.require_finite(&pin, stable, observed + AGE, AGE),
        Err(PluginTailError::Expired)
    );
    assert_eq!(
        proof.require_finite(&pin, stable, observed, Duration::ZERO),
        Err(PluginTailError::Expired)
    );
    let before_deadline = (observed + AGE)
        .checked_sub(Duration::from_millis(1))
        .unwrap();
    assert_eq!(
        proof
            .require_finite(&pin, stable, before_deadline, AGE)
            .unwrap()
            .frames(),
        0
    );
}

#[test]
fn large_serial_sum_refuses_overflow() {
    let a = finite(u32::MAX - 1, 48_000);
    let almost_full = (0..32).try_fold(a, |v, _| v.in_series(v)).unwrap();
    assert_eq!(almost_full.frames(), u64::from(u32::MAX - 1) << 32);
    assert_eq!(
        almost_full.in_series(almost_full),
        Err(PluginTailError::Overflow)
    );
}
