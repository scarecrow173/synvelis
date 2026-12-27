//! app composition root が所有する live MIDI input ownership（TIM-02、
//! synvelis#126）。
//!
//! app は caller-injected [`MidiInput`] subscription を routing engine とは
//! 別に所有する。composition は最初の attach 前に対応する `InputConfig` を
//! `PluginHostProcessors` へ登録し、generation-scoped
//! [`LiveMidiInputRegistry`] の cloneと backend ownershipをこの ownerへ
//! 引き渡す。各 pump は現在の control generationから handleを引き直すため、
//! stale generationが app layer経由で backendや channelを生かし続けることは
//! ない。

mod metrical;
mod persist;
mod staging;
pub use metrical::{
    PreparedRecordedMidiMetrical, RecordedMidiMetricalError, RecordedMidiMetricalReceipt,
    RecordedMidiMetricalSummary,
};
pub use persist::{MidiTakeCommitError, PreparedMidiTake};
use staging::{ActiveStage, ObservedRead};
use std::collections::BTreeMap;
pub use synvelis_recording::midi_stage::{MidiPunch, MidiStageError, StagedMidiInput};

use crate::external_clock::{ExternalClock, MAX_EXTERNAL_CLOCK_BATCH};
use ruviform_audio_core::device::{DeviceError, DeviceResult};
use ruviform_audio_core::midi_input::{MidiInput, MidiLiveInput, MidiReadStats, TimedMidiInput};
use ruviform_audio_plugin_bridge::{InputConfig, PumpStats};
use ruviform_media_core::{ClockAnchor, EngineFrame, MidiLive1, TimedMidiLive1};
use synvelis_player::{
    LiveMidiInputError, LiveMidiInputHandle, LiveMidiInputRegistry, LiveMidiInputSnapshot,
};
use synvelis_project::ProcessorId;

/// Current exact endpoint identity supplied by the trusted composition
/// that owns an enumerated/opened voice or sync subscription. Display
/// names are not used as connection identities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveMidiEndpointIdentity {
    backend: String,
    port_id: String,
}

impl LiveMidiEndpointIdentity {
    /// Identity of an explicitly opened backend-scoped port.
    ///
    /// # Errors
    /// Empty backend namespace or port identifier.
    pub fn new(
        backend: impl Into<String>,
        port_id: impl Into<String>,
    ) -> Result<Self, DeviceError> {
        let backend = backend.into();
        let port_id = port_id.into();
        if backend.trim().is_empty() || port_id.trim().is_empty() {
            return Err(DeviceError::UnsupportedConfig);
        }
        Ok(Self { backend, port_id })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ControllerPortConflict {
    SharedEndpoint,
    UnprovenOtherEndpoint,
}

/// composition callerが注入する explicit live MIDI input subscription。
/// subscription は headless/backend-agnostic であり、この sliceの
/// production compositionは OS portを列挙も open もしない。
pub struct LiveMidiInput {
    input: OwnedInput,
    config: InputConfig,
    anchor: ClockAnchor,
}

impl LiveMidiInput {
    /// 1 本の subscription legを作る。`anchor` は input stampを解釈する
    /// timestamp-domain calibration であり、composition が最初の callback
    /// 前に attached nodeへ publish する。
    #[must_use]
    pub fn new(input: Box<dyn MidiInput>, config: InputConfig, anchor: ClockAnchor) -> Self {
        Self {
            input: OwnedInput::Voice {
                input,
                endpoint: None,
            },
            config,
            anchor,
        }
    }

    /// Explicit voice owner with current endpoint provenance. The legacy
    /// constructor remains valid for voice delivery, but its unknown
    /// endpoint cannot establish coexistence with a controller input.
    #[must_use]
    pub fn with_endpoint(
        input: Box<dyn MidiInput>,
        endpoint: LiveMidiEndpointIdentity,
        config: InputConfig,
        anchor: ClockAnchor,
    ) -> Self {
        Self {
            input: OwnedInput::Voice {
                input,
                endpoint: Some(endpoint),
            },
            config,
            anchor,
        }
    }

    /// Own an explicitly opened RF voice + sync subscription instead of a
    /// second voice-only subscription. The same read feeds ordinary channel
    /// voice delivery and, only after an App selection, external tempo.
    /// Callers supply the stable backend port ID for this exact subscription.
    #[must_use]
    pub fn with_clock_port(
        input: Box<dyn MidiLiveInput>,
        port_id: String,
        config: InputConfig,
        anchor: ClockAnchor,
    ) -> Self {
        Self {
            input: OwnedInput::WithClock {
                input,
                port_id,
                endpoint: None,
                batch: Vec::with_capacity(MAX_EXTERNAL_CLOCK_BATCH),
                stats: None,
            },
            config,
            anchor,
        }
    }

    /// Explicit voice+sync owner with current backend endpoint provenance.
    /// Voice and clock still share exactly the same physical read.
    #[must_use]
    pub fn with_clock_endpoint(
        input: Box<dyn MidiLiveInput>,
        endpoint: LiveMidiEndpointIdentity,
        config: InputConfig,
        anchor: ClockAnchor,
    ) -> Self {
        Self {
            input: OwnedInput::WithClock {
                input,
                port_id: endpoint.port_id.clone(),
                endpoint: Some(endpoint),
                batch: Vec::with_capacity(MAX_EXTERNAL_CLOCK_BATCH),
                stats: None,
            },
            config,
            anchor,
        }
    }

    /// processor attach へ投影する bridge channel設定。
    #[must_use]
    pub const fn config(&self) -> InputConfig {
        self.config
    }

    /// attached node へ投影する stamp-to-frame calibration。
    #[must_use]
    pub const fn anchor(&self) -> ClockAnchor {
        self.anchor
    }
}

/// semantic processorを keyにする explicit subscription。map型により
/// duplicate processor subscriptionを表現不能にする。
pub type LiveMidiInputSubscriptions = BTreeMap<ProcessorId, LiveMidiInput>;

enum OwnedInput {
    Voice {
        input: Box<dyn MidiInput>,
        endpoint: Option<LiveMidiEndpointIdentity>,
    },
    WithClock {
        input: Box<dyn MidiLiveInput>,
        port_id: String,
        endpoint: Option<LiveMidiEndpointIdentity>,
        batch: Vec<TimedMidiLive1>,
        stats: Option<MidiReadStats>,
    },
}

impl MidiInput for OwnedInput {
    fn read(&mut self, out: &mut Vec<TimedMidiInput>, max: usize) -> DeviceResult<MidiReadStats> {
        match self {
            Self::Voice { input, .. } => input.read(out, max),
            Self::WithClock {
                input,
                batch,
                stats,
                ..
            } => {
                batch.clear();
                *stats = None;
                // Reuse the bridge's voice backpressure allowance. No second
                // read (even to separate Sync from Voice or take statistics).
                let bound = max.min(MAX_EXTERNAL_CLOCK_BATCH);
                let read = input.read(batch, bound)?;
                if batch.len() > bound {
                    return Err(DeviceError::Backend("MIDI live input exceeded read bound"));
                }
                out.extend(batch.iter().filter_map(|record| {
                    let MidiLive1::Voice(event) = record.event else {
                        return None;
                    };
                    Some(TimedMidiInput {
                        stamp: record.stamp,
                        event,
                    })
                }));
                *stats = Some(read);
                Ok(read)
            }
        }
    }

    fn close(&mut self) {
        match self {
            Self::Voice { input, .. } => input.close(),
            Self::WithClock { input, .. } => input.close(),
        }
    }
}

type ClockRead<'a> = (LiveMidiInputHandle, EngineFrame, &'a mut ExternalClock);

struct LiveMidiInputSlot {
    anchor: ClockAnchor,
    input: OwnedInput,
    attempted: u64,
    succeeded: u64,
    wired: bool,
    last_pump: Option<Result<PumpStats, LiveMidiInputError>>,
    snapshot: Option<LiveMidiInputSnapshot>,
}

impl LiveMidiInputSlot {
    fn new(input: OwnedInput, anchor: ClockAnchor) -> Self {
        Self {
            anchor,
            input,
            attempted: 0,
            succeeded: 0,
            wired: false,
            last_pump: None,
            snapshot: None,
        }
    }
}

impl Drop for LiveMidiInputSlot {
    fn drop(&mut self) {
        self.input.close();
    }
}

/// backendや `InputTx` を露出せず capabilities/headless evidenceへ渡す、
/// 1 subscriptionの copyable status。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LiveMidiInputStatus {
    /// control generation存在時に行われた non-RT pump attempt数。
    pub attempted: u64,
    /// stale/input errorなしで完了した pump attempt数。
    pub succeeded: u64,
    /// 直近の generation lookupで live input slotが見つかったか。
    pub wired: bool,
    /// live handleに対する直近 pumpの結果。
    pub last_pump: Option<Result<PumpStats, LiveMidiInputError>>,
    /// 直近の cumulative backend/deferred counter。
    pub snapshot: Option<LiveMidiInputSnapshot>,
}

/// 1回の app cadence pumpの要約。processor別の詳細証跡は
/// [`LiveMidiInputStatus`] に残る。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveMidiInputPumpReport {
    /// attach済みなら、この pumpが解決した control generation。
    pub generation: Option<u64>,
    /// pumpを試行した subscription数。
    pub attempted: usize,
    /// 正常完了した pump数。
    pub succeeded: usize,
    /// 現在 generationで live handleを持たない subscription数。
    pub unwired: usize,
    /// typed errorを返した pump数。
    pub failed: usize,
}

/// explicit live MIDI subscriptionの app-side owner。non-RT onlyであり、
/// pumpは app/UI control cadenceから駆動し、audio callbackや engine run
/// loopから呼んではいけない。
pub struct LiveMidiInputOwner {
    registry: LiveMidiInputRegistry,
    active: Option<ActiveStage>,
    slots: BTreeMap<ProcessorId, LiveMidiInputSlot>,
}

impl LiveMidiInputOwner {
    /// composition-shared registryと caller-injected input backendから
    /// ownerを作る。
    #[must_use]
    pub fn new(registry: LiveMidiInputRegistry, subscriptions: LiveMidiInputSubscriptions) -> Self {
        let slots = subscriptions
            .into_iter()
            .map(|(processor, input)| {
                (processor, LiveMidiInputSlot::new(input.input, input.anchor))
            })
            .collect();
        Self {
            registry,
            slots,
            active: None,
        }
    }

    /// Physical input reads may not be split between a controller and
    /// another voice/record/clock owner. Distinct IDs are sufficient only
    /// inside the same explicitly identified backend namespace.
    pub(crate) fn controller_attachment_available(
        &self,
        backend: &str,
        port_id: &str,
    ) -> Result<(), ControllerPortConflict> {
        for slot in self.slots.values() {
            let known = match &slot.input {
                OwnedInput::Voice { endpoint, .. } => endpoint.as_ref(),
                OwnedInput::WithClock {
                    port_id: existing,
                    endpoint,
                    ..
                } => {
                    if existing == port_id {
                        return Err(ControllerPortConflict::SharedEndpoint);
                    }
                    endpoint.as_ref()
                }
            };
            let known = known.ok_or(ControllerPortConflict::UnprovenOtherEndpoint)?;
            if known.backend != backend {
                return Err(ControllerPortConflict::UnprovenOtherEndpoint);
            }
            if known.port_id == port_id {
                return Err(ControllerPortConflict::SharedEndpoint);
            }
        }
        Ok(())
    }

    /// 全 subscriptionと registry pairingを外す。engine/session pairing
    /// の差替えや project session終了時に呼ぶ。
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// appが所有する explicit subscription数。
    #[must_use]
    pub fn subscription_count(&self) -> usize {
        self.slots.len()
    }

    /// この ownerが subscription pairingを持たないか。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// composition-shared registry経由で `generation`/`processor` の
    /// live handleを引く。read-only evidenceであり、input channelを
    /// cache も vend もしない。
    #[must_use]
    pub fn handle(&self, generation: u64, processor: ProcessorId) -> Option<LiveMidiInputHandle> {
        self.registry.handle(generation, processor)
    }

    /// The port/anchor are those used by this slot's single full-stream reader.
    pub(crate) fn clock_port(&self, processor: ProcessorId) -> Option<(&str, ClockAnchor)> {
        let slot = self.slots.get(&processor)?;
        let OwnedInput::WithClock { port_id, .. } = &slot.input else {
            return None;
        };
        Some((port_id, slot.anchor))
    }

    /// subscribed processor 1件の copyable status。
    #[must_use]
    pub fn status(&self, processor: ProcessorId) -> Option<LiveMidiInputStatus> {
        self.slots.get(&processor).map(|slot| LiveMidiInputStatus {
            attempted: slot.attempted,
            succeeded: slot.succeeded,
            wired: slot.wired,
            last_pump: slot.last_pump,
            snapshot: slot.snapshot,
        })
    }

    /// `generation` で live handleを持つ各 subscriptionについて non-RT
    /// pumpを 1回行う。generationは cadence tickごとに attached control
    /// surfaceから供給され、handleは generation間で cacheしない。
    pub fn pump(&mut self, generation: Option<u64>) -> LiveMidiInputPumpReport {
        self.pump_with_clock(generation, None)
    }

    pub(crate) fn pump_with_clock(
        &mut self,
        generation: Option<u64>,
        mut clock_read: Option<ClockRead<'_>>,
    ) -> LiveMidiInputPumpReport {
        let mut report = LiveMidiInputPumpReport {
            generation,
            ..LiveMidiInputPumpReport::default()
        };
        let Some(generation) = generation else {
            if let Some((_, _, clock)) = clock_read {
                clock.clear();
            }
            return report;
        };
        for (&processor, slot) in &mut self.slots {
            slot.attempted = slot.attempted.saturating_add(1);
            report.attempted = report.attempted.saturating_add(1);
            let Some(handle) = self.registry.handle(generation, processor) else {
                slot.wired = false;
                report.unwired = report.unwired.saturating_add(1);
                continue;
            };
            slot.wired = true;
            let result = if let Some(active) = self.active.as_mut().filter(|s| s.handle == handle) {
                let mut reader = ObservedRead {
                    backend: &mut slot.input,
                    stage: &mut active.stage,
                };
                let result = self.registry.pump(handle, &mut reader);
                if result.is_err() {
                    active.stage.fail(MidiStageError::ReadFailed);
                }
                result
            } else {
                self.registry.pump(handle, &mut slot.input)
            };
            if clock_read
                .as_ref()
                .is_some_and(|(selected, _, _)| *selected == handle)
                && let Some((_, now, clock)) = clock_read.take()
            {
                if result.is_ok()
                    && let OwnedInput::WithClock {
                        port_id,
                        batch,
                        stats: Some(stats),
                        ..
                    } = &slot.input
                {
                    clock.ingest(port_id, batch, *stats, now);
                } else {
                    // A failed/missing read cannot be joined to the next one.
                    clock.clear();
                }
            }
            if result.is_ok() {
                slot.succeeded = slot.succeeded.saturating_add(1);
                report.succeeded = report.succeeded.saturating_add(1);
            } else {
                report.failed = report.failed.saturating_add(1);
            }
            slot.last_pump = Some(result);
            slot.snapshot = self.registry.snapshot(handle);
        }
        if let Some((_, _, clock)) = clock_read {
            // The selected handle disappeared before the read.
            clock.clear();
        }
        report
    }

    /// fail-closed handle契約を deterministic に検査する integration
    /// test専用入口。production cadenceは handleを受け取らず現在の
    /// generationを引き直す [`Self::pump`] を使う。
    #[doc(hidden)]
    pub fn pump_handle_for_test(
        &mut self,
        processor: ProcessorId,
        handle: LiveMidiInputHandle,
    ) -> Result<PumpStats, LiveMidiInputError> {
        let Some(slot) = self.slots.get_mut(&processor) else {
            return Err(LiveMidiInputError::StaleGeneration);
        };
        self.registry.pump(handle, &mut slot.input)
    }
}

impl Default for LiveMidiInputOwner {
    fn default() -> Self {
        Self {
            registry: LiveMidiInputRegistry::new(),
            active: None,
            slots: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod controller_ownership_tests {
    use super::*;
    use ruviform_audio_core::midi_input::{
        MidiInputInfo, MidiInputPort, MidiPortCapabilities, MidiPortOrigin, mock::MockBackend,
    };
    use ruviform_media_core::{ClockDomainId, ClockEpochId, TimeBase, TimestampProvenance};

    #[test]
    fn existing_voice_owner_requires_exact_disjoint_endpoint_provenance() {
        let mut backend = MockBackend::new();
        let domain = ClockDomainId::new(70);
        let port = backend.add_port(MidiInputInfo::new(
            "voice-a".into(),
            "same label".into(),
            MidiPortOrigin::External,
            MidiPortCapabilities::stamped(false, domain),
        ));
        let anchor = ClockAnchor {
            domain,
            stamp_ticks: 0,
            stamp_base: TimeBase::sample_rate(48_000).unwrap(),
            frame: EngineFrame::new(ClockEpochId::new(1), 0),
            calibration: TimestampProvenance::Carried,
        };
        let mut owner = LiveMidiInputOwner::new(
            LiveMidiInputRegistry::new(),
            BTreeMap::from([(
                ProcessorId::new(1),
                LiveMidiInput::new(port.open().unwrap(), InputConfig::new(8), anchor),
            )]),
        );
        assert!(port.is_open());
        assert_eq!(
            owner.controller_attachment_available("mock", "different"),
            Err(ControllerPortConflict::UnprovenOtherEndpoint)
        );
        owner.clear();
        assert!(port.is_closed());

        let mut backend = MockBackend::new();
        let port = backend.add_port(MidiInputInfo::new(
            "voice-a".into(),
            "same label".into(),
            MidiPortOrigin::External,
            MidiPortCapabilities::stamped(false, domain),
        ));
        let endpoint = LiveMidiEndpointIdentity::new("mock", "voice-a").unwrap();
        let mut owner = LiveMidiInputOwner::new(
            LiveMidiInputRegistry::new(),
            BTreeMap::from([(
                ProcessorId::new(1),
                LiveMidiInput::with_endpoint(
                    port.open().unwrap(),
                    endpoint,
                    InputConfig::new(8),
                    anchor,
                ),
            )]),
        );
        assert_eq!(
            owner.controller_attachment_available("mock", "voice-a"),
            Err(ControllerPortConflict::SharedEndpoint)
        );
        assert_eq!(
            owner.controller_attachment_available("other", "different"),
            Err(ControllerPortConflict::UnprovenOtherEndpoint)
        );
        assert!(
            owner
                .controller_attachment_available("mock", "controller-b")
                .is_ok()
        );
        assert!(port.is_open());
        owner.clear();
        assert!(port.is_closed());
    }
}
