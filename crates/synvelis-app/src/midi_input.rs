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

mod persist;
mod staging;
pub use persist::{MidiTakeCommitError, PreparedMidiTake};
use staging::{ActiveStage, ObservedRead};
use std::collections::BTreeMap;
pub use synvelis_recording::midi_stage::{MidiPunch, MidiStageError, StagedMidiInput};

use ruviform_audio_core::midi_input::MidiInput;
use ruviform_audio_plugin_bridge::{InputConfig, PumpStats};
use ruviform_media_core::ClockAnchor;
use synvelis_player::{
    LiveMidiInputError, LiveMidiInputHandle, LiveMidiInputRegistry, LiveMidiInputSnapshot,
};
use synvelis_project::ProcessorId;

/// composition callerが注入する explicit live MIDI input subscription。
/// subscription は headless/backend-agnostic であり、この sliceの
/// production compositionは OS portを列挙も open もしない。
pub struct LiveMidiInput {
    input: Box<dyn MidiInput>,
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
            input,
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

struct LiveMidiInputSlot {
    anchor: ClockAnchor,
    input: Box<dyn MidiInput>,
    attempted: u64,
    succeeded: u64,
    wired: bool,
    last_pump: Option<Result<PumpStats, LiveMidiInputError>>,
    snapshot: Option<LiveMidiInputSnapshot>,
}

impl LiveMidiInputSlot {
    fn new(input: Box<dyn MidiInput>, anchor: ClockAnchor) -> Self {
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
        let mut report = LiveMidiInputPumpReport {
            generation,
            ..LiveMidiInputPumpReport::default()
        };
        let Some(generation) = generation else {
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
                    backend: slot.input.as_mut(),
                    stage: &mut active.stage,
                };
                let result = self.registry.pump(handle, &mut reader);
                if result.is_err() {
                    active.stage.fail(MidiStageError::ReadFailed);
                }
                result
            } else {
                self.registry.pump(handle, slot.input.as_mut())
            };
            if result.is_ok() {
                slot.succeeded = slot.succeeded.saturating_add(1);
                report.succeeded = report.succeeded.saturating_add(1);
            } else {
                report.failed = report.failed.saturating_add(1);
            }
            slot.last_pump = Some(result);
            slot.snapshot = self.registry.snapshot(handle);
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
        self.registry.pump(handle, slot.input.as_mut())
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
