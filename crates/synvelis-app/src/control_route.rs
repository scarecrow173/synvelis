//! Non-RT control-plane projection over the currently attached legacy
//! engine or split callback's control half. The RT callback, device clock
//! and host report ownership remain with the existing session engine.
//! No physical call window or RT applied receipt is inferred here.
use ruviform_media_core::{EngineFrame, MediaTime, TimeBase, TransportSpan};
use synvelis_player::{
    DispatchCycle, FastControlOutcome, FastControlWrite, ParamNoticeDrainReport, PluginReportDrain,
    ReportDrainReport, RoutingControlDispatch, SurfaceReport, TickReport,
};
use synvelis_project::{BeatPoint, ControlTraceKey, ParameterTargetId, ProcessorId, Project};

use crate::{SessionRoutingControl, SessionRoutingEngine};

#[derive(Copy, Clone)]
pub(crate) enum AppControlRoute<'a> {
    Legacy(&'a SessionRoutingEngine),
    Split(&'a SessionRoutingControl),
}

impl AppControlRoute<'_> {
    pub(crate) fn tick(
        self,
        project: &Project,
        pos: BeatPoint,
        position: MediaTime,
    ) -> Option<TickReport> {
        match self {
            Self::Legacy(engine) => engine.control_tick(project, pos, position),
            Self::Split(control) => control.control_tick(project, pos, position),
        }
    }

    pub(crate) fn drain_reports(self, drain: &PluginReportDrain) -> Option<ReportDrainReport> {
        match self {
            Self::Legacy(engine) => engine.control_drain_reports(drain),
            Self::Split(control) => control.control_drain_reports(drain),
        }
    }

    pub(crate) fn drain_notices(
        self,
        drain: &PluginReportDrain,
        project: &Project,
    ) -> Option<ParamNoticeDrainReport> {
        match self {
            Self::Legacy(engine) => engine.control_drain_param_notices(drain, project),
            Self::Split(control) => control.control_drain_param_notices(drain, project),
        }
    }

    pub(crate) fn drain_observations(self) -> Vec<DispatchCycle> {
        match self {
            Self::Legacy(engine) => engine.control_drain_observations(),
            Self::Split(control) => control.control_drain_observations(),
        }
    }

    pub(crate) fn fast_control(
        self,
        project: &Project,
        write: FastControlWrite,
    ) -> Option<FastControlOutcome> {
        match self {
            Self::Legacy(engine) => engine.control_fast_control(project, write),
            Self::Split(control) => control.control_fast_control(project, write),
        }
    }

    pub(crate) fn report(self) -> Option<SurfaceReport> {
        match self {
            Self::Legacy(engine) => engine.control_report(),
            Self::Split(control) => control.control_report(),
        }
    }

    pub(crate) fn generation(self) -> Option<u64> {
        match self {
            Self::Legacy(engine) => engine.control_generation(),
            Self::Split(control) => control.control_generation(),
        }
    }

    pub(crate) fn frame_base(self) -> Option<TimeBase> {
        match self {
            Self::Legacy(engine) => engine.control_frame_base(),
            Self::Split(control) => control.control_frame_base(),
        }
    }

    pub(crate) fn last_block(self) -> Option<String> {
        match self {
            Self::Legacy(engine) => engine.control_last_block(),
            Self::Split(control) => control.control_last_block(),
        }
    }

    pub(crate) fn last_error(self) -> Option<String> {
        match self {
            Self::Legacy(engine) => engine.last_control_error(),
            Self::Split(control) => control.last_control_error(),
        }
    }

    pub(crate) fn trace_key(self, target: ParameterTargetId) -> Option<ControlTraceKey> {
        match self {
            Self::Legacy(engine) => engine.control_trace_key(target),
            Self::Split(control) => control.control_trace_key(target),
        }
    }

    pub(crate) fn source_map_generation(self) -> Option<u64> {
        match self {
            Self::Legacy(engine) => engine.source_map(),
            Self::Split(control) => control.source_map(),
        }
        .map(|map| map.generation)
    }

    pub(crate) fn active_generation(self) -> Option<u64> {
        let actual = match self {
            Self::Legacy(engine) => engine.rt_status(),
            Self::Split(control) => control.rt_status(),
        }
        .active_generation;
        (actual != 0).then_some(actual)
    }

    pub(crate) fn observe_cycle(
        self,
        processor: ProcessorId,
        generation: u64,
        span: &TransportSpan,
        call_start: EngineFrame,
        call_frames: u32,
    ) -> Option<DispatchCycle> {
        match self {
            Self::Legacy(engine) => {
                engine.control_observe_cycle(processor, generation, span, call_start, call_frames)
            }
            Self::Split(control) => {
                control.control_observe_cycle(processor, generation, span, call_start, call_frames)
            }
        }
    }

    pub(crate) fn with_dispatch<R>(
        self,
        f: impl FnOnce(&mut RoutingControlDispatch) -> R,
    ) -> Option<R> {
        match self {
            Self::Legacy(engine) => engine.with_control_dispatch(f),
            Self::Split(control) => control.with_control_dispatch(f),
        }
    }
}
