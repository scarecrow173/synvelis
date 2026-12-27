//! Non-RT explicit controller feedback output and current App reference
//! projection. Accepted output is not a physical delivery receipt.
//! Stopped internal references and separately attested initial-host plugin
//! reports use distinct authorities; no rolling transport claim.

use std::collections::{BTreeMap, BTreeSet};

use ruviform_audio_core::{
    device::DeviceError,
    midi_input::MidiSupport,
    midi_output::{MidiOutput, MidiOutputEnumerator, MidiOutputInfo, MidiOutputPort},
};
use ruviform_media_core::{MidiChannel, MidiController, MidiEvent, MidiGroup, MidiKind, MidiValue};
use synvelis_player::routing_control::CurrentPluginReadback;
use synvelis_project::{
    ControlOwner, ControllerCcAddress, ControllerMapping, ControllerMappingId, ControllerSourceId,
    ParameterTarget, Project, ProjectRevision, ValueKind, control::quantize_value,
    controller::ProjectBaselineIdentity,
};

use super::{ControllerClockWitness, ControllerGrantId};

mod app_projection;
mod echo_ledger;
pub(super) use app_projection::AppFeedback;
use echo_ledger::{EchoReservationFault, EchoReservations};

const MAX_FEEDBACK_ROWS: usize = 4096;
const FEEDBACK_INTERVAL_MS: u64 = 10;

/// Typed rejection of current controller feedback or output attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputFault {
    /// The explicit catalog selection is no longer current.
    StaleSelection,
    /// That backend endpoint already has an output grant.
    DuplicateEndpoint,
    /// The backend advertises duplicate endpoint identities.
    AmbiguousSelection,
    /// The logical slot already has an output owner.
    OccupiedSlot,
    /// The logical source is not in the current Project.
    UnknownSlot,
    /// This finite output supports only explicit MIDI1 CC.
    WrongProtocol,
    /// The current output permission or handle retired.
    StaleGrant,
    /// No valid current device clock can qualify the operation.
    UntrustedClock,
    /// The observation is not for the current row, grant or generation.
    StaleObservation,
    /// The authored mapping no longer exists.
    MissingMapping,
    /// The authored mapping is disabled.
    Disabled,
    /// No explicit feedback address is authored.
    NoFeedbackAddress,
    /// The address is not proven distinct from eligible input/other output.
    FeedbackCollision,
    /// The current stopped reference or actual initial-host report is unavailable.
    UnprovenReference,
    /// The internal reference has no legal seven-bit representation.
    ValueOutsideRange,
    /// The bounded feedback history would be exceeded.
    TooManyRows,
    /// A new accepted-address reservation cannot be retained safely.
    EchoBudget,
    /// The process-local grant identity counter is exhausted.
    Exhausted,
    /// The actual backend rejected or lost its operation.
    Backend(DeviceError),
}

impl std::fmt::Display for OutputFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "controller feedback rejected: {self:?}")
    }
}

impl std::error::Error for OutputFault {}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct OutputGrantId(u64);

/// Process-local observation of an existing output grant for mounted UI.
/// Its token is never serialized or accepted as caller-supplied authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutputGrantStamp {
    pub(crate) slot: ControllerSourceId,
    pub(crate) backend: String,
    id: OutputGrantId,
}

/// Opaque exact output selection from the current explicit catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputChoice {
    catalog: u64,
    baseline: ProjectBaselineIdentity,
    backend: String,
    info: MidiOutputInfo,
}

impl OutputChoice {
    /// The explicitly enumerated backend namespace.
    #[must_use]
    pub fn backend(&self) -> &str {
        &self.backend
    }

    /// Current advertised metadata; a label is not a grant.
    #[must_use]
    pub const fn info(&self) -> &MidiOutputInfo {
        &self.info
    }
}

struct CatalogEntry {
    info: MidiOutputInfo,
    port: Box<dyn MidiOutputPort>,
}

struct OutputCatalog {
    token: u64,
    backend: String,
    baseline: ProjectBaselineIdentity,
    entries: Vec<CatalogEntry>,
}

#[derive(Clone, Debug, PartialEq)]
struct ObservedReference {
    grant: OutputGrantId,
    clock: ControllerClockWitness,
    revision: ProjectRevision,
    generation: u64,
    row: ControllerMapping,
    target: ParameterTarget,
    source: ReferenceSource,
    cause: ReferenceCause,
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum ReferenceSource {
    Internal(f64),
    Plugin(CurrentPluginReadback),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ReferenceCause {
    Independent,
    ControllerInput(ControllerMappingId),
}

#[derive(Clone, Debug, PartialEq)]
struct FeedbackKey {
    row: ControllerMapping,
    target: ParameterTarget,
    generation: u64,
}

#[derive(Clone, Debug)]
struct SuccessfullySent {
    key: FeedbackKey,
    revision: ProjectRevision,
    code: u8,
}

#[derive(Clone, Debug)]
struct InputEcho {
    key: FeedbackKey,
    code: u8,
}

#[derive(Default)]
struct FeedbackHistory {
    last_attempt_ms: Option<u64>,
    sent: Option<SuccessfullySent>,
    echo: Option<InputEcho>,
}

struct OutputGrant {
    id: OutputGrantId,
    backend: String,
    info: MidiOutputInfo,
    port: Box<dyn MidiOutputPort>,
    output: Box<dyn MidiOutput>,
    owner: ControllerClockWitness,
    history: BTreeMap<ControllerMappingId, FeedbackHistory>,
    last_now_ms: Option<u64>,
}

impl OutputGrant {
    fn still_current(&self, clock: &ControllerClockWitness) -> bool {
        self.owner.same_owner(clock) && self.port.info() == self.info
    }
}

/// Latest qualified non-RT send decision; not a physical receipt.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FeedbackOutcome {
    /// The selected live backend accepted this seven-bit value.
    Sent(u8),
    /// Current context already accepted the same value.
    Unchanged,
    /// Fresh observation arrived within the minimum send interval.
    Throttled,
    /// The value originated in this mapping's own current input.
    InputEchoSuppressed,
}

/// The App mints this projection from actual live state; owner fixtures
/// use explicitly supplied deterministic reference values. No
/// observation is a reusable output grant or plugin report.
struct FeedbackContext<'a> {
    project: &'a Project,
    revision: ProjectRevision,
    clock: &'a ControllerClockWitness,
    generation: u64,
    input_grants: &'a BTreeMap<ControllerSourceId, ControllerGrantId>,
    now_ms: u64,
}

#[derive(Default)]
struct OutputOwner {
    next_token: u64,
    catalog: Option<OutputCatalog>,
    grants: BTreeMap<ControllerSourceId, OutputGrant>,
    echo_reservations: EchoReservations,
}

impl OutputOwner {
    fn issue(&mut self) -> Result<u64, OutputFault> {
        self.next_token = self
            .next_token
            .checked_add(1)
            .ok_or(OutputFault::Exhausted)?;
        Ok(self.next_token)
    }

    fn enumerate(
        &mut self,
        backend: &str,
        enumerator: &dyn MidiOutputEnumerator,
        baseline: ProjectBaselineIdentity,
    ) -> Result<Vec<OutputChoice>, OutputFault> {
        let retired = self
            .grants
            .iter()
            .filter_map(|(slot, grant)| (grant.backend == backend).then_some(*slot))
            .collect::<Vec<_>>();
        for slot in retired {
            self.revoke(slot);
        }
        self.catalog = None;
        if backend.trim().is_empty() {
            return Err(OutputFault::StaleSelection);
        }
        let token = self.issue()?;
        let entries = enumerator
            .output_ports()
            .map_err(OutputFault::Backend)?
            .into_iter()
            .map(|port| CatalogEntry {
                info: port.info(),
                port,
            })
            .collect::<Vec<_>>();
        let choices = entries
            .iter()
            .map(|entry| OutputChoice {
                catalog: token,
                baseline: baseline.clone(),
                backend: backend.into(),
                info: entry.info.clone(),
            })
            .collect();
        self.catalog = Some(OutputCatalog {
            token,
            backend: backend.into(),
            baseline,
            entries,
        });
        Ok(choices)
    }

    fn attach(
        &mut self,
        slot: ControllerSourceId,
        choice: &OutputChoice,
        project: &Project,
        clock: &ControllerClockWitness,
    ) -> Result<OutputGrantId, OutputFault> {
        if !project.control.controller_sources.contains_key(&slot) {
            return Err(OutputFault::UnknownSlot);
        }
        if self.grants.contains_key(&slot) {
            return Err(OutputFault::OccupiedSlot);
        }
        if self.grants.len() >= MAX_FEEDBACK_ROWS {
            return Err(OutputFault::TooManyRows);
        }
        if !clock.same_owner(clock) || clock.now.frame() == 0 {
            return Err(OutputFault::UntrustedClock);
        }
        if self
            .grants
            .values()
            .any(|g| g.backend == choice.backend && g.info.id == choice.info.id)
        {
            return Err(OutputFault::DuplicateEndpoint);
        }
        let catalog = self.catalog.as_mut().ok_or(OutputFault::StaleSelection)?;
        if catalog.token != choice.catalog
            || catalog.backend != choice.backend
            || catalog.baseline != choice.baseline
            || choice.baseline != clock.baseline
        {
            return Err(OutputFault::StaleSelection);
        }
        let matches = catalog
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.info.id == choice.info.id)
            .collect::<Vec<_>>();
        if matches.len() > 1 {
            return Err(OutputFault::AmbiguousSelection);
        }
        let [(index, entry)] = matches.as_slice() else {
            return Err(OutputFault::StaleSelection);
        };
        if entry.info != choice.info || entry.port.info() != entry.info || entry.info.id.is_empty()
        {
            return Err(OutputFault::StaleSelection);
        }
        let caps = entry.info.capabilities;
        if caps.supports_ump
            || caps.protocols.midi1_channel_voice != MidiSupport::Supported
            || caps.protocols.ump_midi1_channel_voice != MidiSupport::Unsupported
            || caps.protocols.ump_midi2_channel_voice != MidiSupport::Unsupported
        {
            return Err(OutputFault::WrongProtocol);
        }
        let index = *index;
        let CatalogEntry { info, port } = catalog.entries.remove(index);
        let id = OutputGrantId(self.issue()?);
        let mut output = port.open().map_err(OutputFault::Backend)?;
        if port.info() != info {
            output.close();
            return Err(OutputFault::StaleSelection);
        }
        self.grants.insert(
            slot,
            OutputGrant {
                id,
                backend: choice.backend.clone(),
                info,
                port,
                output,
                owner: clock.clone(),
                history: BTreeMap::new(),
                last_now_ms: None,
            },
        );
        Ok(id)
    }

    fn revoke(&mut self, slot: ControllerSourceId) -> bool {
        if let Some(mut grant) = self.grants.remove(&slot) {
            grant.output.close();
            true
        } else {
            false
        }
    }

    fn clear(&mut self) {
        for (_, mut grant) in std::mem::take(&mut self.grants) {
            grant.output.close();
        }
        self.catalog = None;
    }

    fn retire_stale(&mut self, project: &Project, clock: &ControllerClockWitness) {
        let slots = self
            .grants
            .iter()
            .filter_map(|(slot, grant)| {
                (!project.control.controller_sources.contains_key(slot)
                    || !grant.still_current(clock))
                .then_some(*slot)
            })
            .collect::<Vec<_>>();
        for slot in slots {
            self.revoke(slot);
        }
    }

    /// Current explicit non-loop reservations. No physical event has
    /// been sent; the actual input path applies this set before both
    /// Learn and normal mapping delivery.
    fn reservations(&mut self, ctx: &FeedbackContext<'_>) -> BTreeSet<ControllerCcAddress> {
        self.retire_stale(ctx.project, ctx.clock);
        let current = ctx.input_grants.values().copied().collect();
        let mut reserved = self.echo_reservations.active_addresses(&current);
        if ctx.generation != 0
            && !self.grants.is_empty()
            && ctx.project.control.controller_mappings.len() <= MAX_FEEDBACK_ROWS
        {
            reserved.extend(
                ctx.project
                    .control
                    .controller_mappings
                    .values()
                    .filter_map(|row| {
                        self.grants.get(&row.source)?;
                        let target = ctx.project.control.targets.get(&row.target)?;
                        if !internal_reference_target(target)
                            && !plugin_feedback_target(ctx, target)
                        {
                            return None;
                        }
                        eligible_address(ctx, row).ok()
                    }),
            );
        }
        reserved
    }

    /// Pull the latest current observation. There is deliberately no
    /// deferred send queue: a throttled observation is not authority
    /// to send later, the next cadence must qualify a fresh value.
    fn publish_current(
        &mut self,
        ctx: &FeedbackContext<'_>,
        observation: &ObservedReference,
    ) -> Result<FeedbackOutcome, OutputFault> {
        let slot = observation.row.source;
        self.retire_stale(ctx.project, ctx.clock);
        let grant = self.grants.get_mut(&slot).ok_or(OutputFault::StaleGrant)?;
        let (key, address, code) = qualify(ctx, observation, grant.id)?;
        if grant.last_now_ms.is_some_and(|old| ctx.now_ms < old) {
            return Err(OutputFault::UntrustedClock);
        }
        grant.last_now_ms = Some(ctx.now_ms);
        grant.owner.now = ctx.clock.now;
        let row_id = key.row.id;
        grant.history.retain(|id, _| {
            ctx.project
                .control
                .controller_mappings
                .get(id)
                .is_some_and(|m| m.source == slot && m.enabled && m.feedback_address.is_some())
        });
        if !grant.history.contains_key(&row_id) && grant.history.len() >= MAX_FEEDBACK_ROWS {
            return Err(OutputFault::TooManyRows);
        }
        let history = grant.history.entry(row_id).or_default();
        if matches!(observation.cause, ReferenceCause::ControllerInput(id) if id == row_id) {
            // Keep echo evidence distinct from actual successful sends.
            // Another cadence seeing the same physical code must not
            // turn a previously suppressed input event into an echo.
            history.echo = Some(InputEcho { key, code });
            return Ok(FeedbackOutcome::InputEchoSuppressed);
        }
        if history
            .echo
            .as_ref()
            .is_some_and(|e| e.key == key && e.code == code)
        {
            return Ok(FeedbackOutcome::InputEchoSuppressed);
        }
        history.echo = None;
        if history.sent.as_ref().is_some_and(|last| {
            last.key == key && last.revision == ctx.revision && last.code == code
        }) {
            return Ok(FeedbackOutcome::Unchanged);
        }
        if let Some(last) = history.last_attempt_ms {
            let elapsed = ctx
                .now_ms
                .checked_sub(last)
                .ok_or(OutputFault::UntrustedClock)?;
            if elapsed < FEEDBACK_INTERVAL_MS {
                return Ok(FeedbackOutcome::Throttled);
            }
        }
        let event = feedback_event(address, code)?;
        let current = ctx.input_grants.values().copied().collect();
        match self
            .echo_reservations
            .send(address, &current, || grant.output.send(event))
        {
            Ok(()) => {}
            Err(EchoReservationFault::Exhausted) => return Err(OutputFault::EchoBudget),
            Err(EchoReservationFault::Backend(error)) => {
                // Fail closed: no stale replay. Prior accepted echo
                // reservations independently outlive output revoke.
                self.revoke(slot);
                return Err(OutputFault::Backend(error));
            }
        }
        history.last_attempt_ms = Some(ctx.now_ms);
        history.sent = Some(SuccessfullySent {
            key,
            revision: ctx.revision,
            code,
        });
        Ok(FeedbackOutcome::Sent(code))
    }
}

impl Drop for OutputOwner {
    fn drop(&mut self) {
        self.clear();
    }
}

fn qualify(
    ctx: &FeedbackContext<'_>,
    observation: &ObservedReference,
    grant: OutputGrantId,
) -> Result<(FeedbackKey, ControllerCcAddress, u8), OutputFault> {
    if observation.grant != grant
        || &observation.clock != ctx.clock
        || observation.revision != ctx.revision
        || observation.generation == 0
        || observation.generation != ctx.generation
    {
        return Err(OutputFault::StaleObservation);
    }
    if ctx.project.control.controller_mappings.len() > MAX_FEEDBACK_ROWS {
        return Err(OutputFault::TooManyRows);
    }
    let row = ctx
        .project
        .control
        .controller_mappings
        .get(&observation.row.id)
        .ok_or(OutputFault::MissingMapping)?;
    if *row != observation.row {
        return Err(OutputFault::StaleObservation);
    }
    let address = eligible_address(ctx, row)?;
    let target = ctx
        .project
        .control
        .targets
        .get(&row.target)
        .ok_or(OutputFault::UnprovenReference)?;
    if *target != observation.target {
        return Err(OutputFault::StaleObservation);
    }
    let normalized = match observation.source {
        ReferenceSource::Internal(value) if internal_reference_target(target) => value,
        ReferenceSource::Plugin(report)
            if plugin_feedback_target(ctx, target)
                && report.target() == target.id
                && report.revision() == ctx.revision
                && report.graph_generation() == ctx.generation
                && report.capability_generation().get() == 1
                && observation.cause == ReferenceCause::Independent =>
        {
            report.value()
        }
        _ => return Err(OutputFault::UnprovenReference),
    };
    let code = inverse_code(row, target, normalized)?;
    Ok((
        FeedbackKey {
            row: row.clone(),
            target: target.clone(),
            generation: ctx.generation,
        },
        address,
        code,
    ))
}

fn internal_reference_target(target: &ParameterTarget) -> bool {
    target.capability.is_none() && !matches!(target.owner, ControlOwner::Processor(_))
}

fn plugin_feedback_target(ctx: &FeedbackContext<'_>, target: &ParameterTarget) -> bool {
    matches!(target.owner, ControlOwner::Processor(_))
        && target.capability.is_some()
        && !target.is_readonly()
        // The SDK's initial actual report has no producer-origin token.
        // Until controller-authored plugin input and its report can be
        // causally correlated, this finite slice allows output-only on
        // that target. Any current eligible input mapping to it blocks.
        && !ctx.project.control.controller_mappings.values().any(|mapping| {
            mapping.enabled && mapping.target == target.id
                && ctx.input_grants.contains_key(&mapping.source)
        })
}

fn eligible_address(
    ctx: &FeedbackContext<'_>,
    row: &ControllerMapping,
) -> Result<ControllerCcAddress, OutputFault> {
    if !row.enabled {
        return Err(OutputFault::Disabled);
    }
    let address = row.feedback_address.ok_or(OutputFault::NoFeedbackAddress)?;
    if row.cc == address
        || ctx
            .project
            .control
            .controller_mappings
            .values()
            .any(|other| {
                other.enabled && ctx.input_grants.contains_key(&other.source) && other.cc == address
            })
        || ctx
            .project
            .control
            .controller_mappings
            .values()
            .any(|other| {
                other.id != row.id
                    && other.enabled
                    && other.source == row.source
                    && other.feedback_address == Some(address)
            })
    {
        return Err(OutputFault::FeedbackCollision);
    }
    Ok(address)
}

fn feedback_event(address: ControllerCcAddress, code: u8) -> Result<MidiEvent, OutputFault> {
    Ok(MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(address.channel()).map_err(|_| OutputFault::FeedbackCollision)?,
        kind: MidiKind::ControlChange {
            controller: MidiController::new(address.controller())
                .map_err(|_| OutputFault::FeedbackCollision)?,
            value: MidiValue::from_u7(code),
        },
    })
}

#[allow(clippy::float_cmp)] // discrete legal reference is exactly the target's quantizer output
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // rounded validated [0,127] conversion
fn inverse_code(
    row: &ControllerMapping,
    target: &ParameterTarget,
    value: f64,
) -> Result<u8, OutputFault> {
    target
        .kind
        .validate()
        .map_err(|_| OutputFault::UnprovenReference)?;
    let min = row.range.min();
    let max = row.range.max();
    if !value.is_finite() || !(min.min(max)..=min.max(max)).contains(&value) {
        return Err(OutputFault::ValueOutsideRange);
    }
    if target.kind != ValueKind::Continuous && quantize_value(target.kind, value) != value {
        return Err(OutputFault::UnprovenReference);
    }
    let scaled = ((value - min) / (max - min) * 127.0).round();
    if !(0.0..=127.0).contains(&scaled) {
        return Err(OutputFault::ValueOutsideRange);
    }
    let code = scaled as u8;
    if target.kind != ValueKind::Continuous
        && row
            .range
            .map_value(code, target)
            .map_err(|_| OutputFault::UnprovenReference)?
            != value
    {
        // A legal stepped value that this authored range/7bit code
        // cannot represent must not be presented as a matching knob.
        return Err(OutputFault::ValueOutsideRange);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_audio_core::midi_output::{
        MidiPortCapabilities, MidiPortOrigin,
        mock::{MockBackend, MockPort},
    };
    use ruviform_media_core::{ClockEpochId, EngineFrame, TimeBase};
    use synvelis_project::{
        AutomationTimeScope, Command, ControllerMappingSpec, ControllerRange, CounterIdGenerator,
        MASTER_FADER_RAW, ParamMapping, ParameterRole, ParameterTargetId, ProjectController,
        ProjectId, ProjectOp, RuntimeClockEpochRef, RuntimeInstanceId, TargetCapability,
    };

    fn controller() -> ProjectController {
        ProjectController::new(
            Project::new(ProjectId::new(0), "feedback"),
            Box::new(CounterIdGenerator::new(1)),
        )
    }

    fn apply(c: &mut ProjectController, op: ProjectOp) {
        c.apply(Command {
            expected_revision: c.live_revision(),
            op,
        })
        .unwrap();
    }

    fn clock(c: &ProjectController, frame: u64, epoch: u64) -> ControllerClockWitness {
        ControllerClockWitness {
            baseline: c.baseline_identity(),
            runtime: RuntimeInstanceId(70),
            geometry: 3,
            max_callback_frames: 256,
            device_epoch: RuntimeClockEpochRef(epoch),
            now: EngineFrame::new(ClockEpochId::new(epoch), frame),
            frame_base: TimeBase::sample_rate(48_000).unwrap(),
        }
    }

    fn info(id: &str) -> MidiOutputInfo {
        MidiOutputInfo::new(
            id.into(),
            "Same motor label".into(),
            MidiPortOrigin::Virtual,
            MidiPortCapabilities::midi1_unstamped(),
        )
    }

    fn slot(c: &mut ProjectController, name: &str) -> ControllerSourceId {
        let id = ControllerSourceId::new(c.peek_raw_id());
        apply(c, ProjectOp::AddControllerSource { name: name.into() });
        id
    }

    fn mapping(
        c: &mut ProjectController,
        slot: ControllerSourceId,
        target: ParameterTargetId,
        input: u8,
        feedback: u8,
    ) -> ControllerMappingId {
        let id = ControllerMappingId::new(c.peek_raw_id());
        let mut spec = ControllerMappingSpec::new(
            slot,
            ControllerCcAddress::absolute7(2, input).unwrap(),
            target,
        );
        spec.feedback_address = Some(ControllerCcAddress::absolute7(2, feedback).unwrap());
        apply(c, ProjectOp::AddControllerMapping { spec });
        id
    }

    fn target(
        c: &mut ProjectController,
        kind: ValueKind,
        capability: Option<TargetCapability>,
    ) -> ParameterTargetId {
        let id = ParameterTargetId::new(c.peek_raw_id());
        apply(
            c,
            ProjectOp::AddParameterTarget {
                name: "test reference".into(),
                owner: ControlOwner::Project,
                role: ParameterRole::Generic,
                time_scope: AutomationTimeScope::ProjectMusical,
                kind,
                mapping: ParamMapping::Linear,
                capability,
                base: 0.5,
            },
        );
        id
    }

    struct Fixture {
        project: ProjectController,
        owner: OutputOwner,
        port: MockPort,
        other: MockPort,
        slot: ControllerSourceId,
        second: ControllerSourceId,
        mapping: ControllerMappingId,
        second_mapping: ControllerMappingId,
        grant: OutputGrantId,
        first_choice: OutputChoice,
        second_choice: OutputChoice,
    }

    fn fixture() -> Fixture {
        let mut project = controller();
        let a = slot(&mut project, "a");
        let b = slot(&mut project, "b");
        let master = ParameterTargetId::new(MASTER_FADER_RAW);
        let mapping_a = mapping(&mut project, a, master, 74, 75);
        let mapping_b = mapping(&mut project, b, master, 76, 77);
        let mut backend = MockBackend::new();
        let port = backend.add_port(info("a"));
        let other = backend.add_port(info("b"));
        let mut owner = OutputOwner::default();
        let choices = owner
            .enumerate("mock", &backend, project.baseline_identity())
            .unwrap();
        assert_eq!(choices[0].info.name, choices[1].info.name);
        assert_ne!(choices[0].info.id, choices[1].info.id);
        let grant = owner
            .attach(a, &choices[0], project.live(), &clock(&project, 100, 4))
            .unwrap();
        assert!(port.is_open());
        assert!(!other.is_open());
        Fixture {
            project,
            owner,
            port,
            other,
            slot: a,
            second: b,
            mapping: mapping_a,
            second_mapping: mapping_b,
            grant,
            first_choice: choices[0].clone(),
            second_choice: choices[1].clone(),
        }
    }

    fn observation(
        c: &ProjectController,
        clock: &ControllerClockWitness,
        grant: OutputGrantId,
        row: ControllerMappingId,
        value: f64,
        cause: ReferenceCause,
    ) -> ObservedReference {
        let row = c.live().control.controller_mappings[&row].clone();
        ObservedReference {
            grant,
            clock: clock.clone(),
            revision: c.live_revision(),
            generation: 10,
            target: c.live().control.targets[&row.target].clone(),
            row,
            source: ReferenceSource::Internal(value),
            cause,
        }
    }

    fn context<'a>(
        c: &'a ProjectController,
        clock: &'a ControllerClockWitness,
        input_grants: &'a BTreeMap<ControllerSourceId, ControllerGrantId>,
        now_ms: u64,
    ) -> FeedbackContext<'a> {
        FeedbackContext {
            project: c.live(),
            revision: c.live_revision(),
            clock,
            generation: 10,
            input_grants,
            now_ms,
        }
    }

    // Owner-only fixture IDs stand for distinct current input
    // authorities. Actual RF input grants and lifetime are independently
    // exercised by echo_ledger's tests.
    fn input_grants(
        slots: &[ControllerSourceId],
    ) -> BTreeMap<ControllerSourceId, ControllerGrantId> {
        slots
            .iter()
            .copied()
            .map(|slot| {
                (
                    slot,
                    ControllerGrantId(u64::try_from(slot.raw()).unwrap() + 100),
                )
            })
            .collect()
    }

    fn expected(cc: u8, code: u8) -> MidiEvent {
        MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(2).unwrap(),
            kind: MidiKind::ControlChange {
                controller: MidiController::new(cc).unwrap(),
                value: MidiValue::from_u7(code),
            },
        }
    }

    #[test]
    fn grant_is_explicit_separate_and_actual_send_is_rate_limited_and_deduplicated() {
        let mut f = fixture();
        let clock = clock(&f.project, 100, 4);
        let input = input_grants(&[f.slot, f.second]);
        let obs = |value| {
            observation(
                &f.project,
                &clock,
                f.grant,
                f.mapping,
                value,
                ReferenceCause::Independent,
            )
        };
        let unauthorized = observation(
            &f.project,
            &clock,
            f.grant,
            f.second_mapping,
            0.5,
            ReferenceCause::Independent,
        );
        assert_eq!(
            f.owner
                .publish_current(&context(&f.project, &clock, &input, 0), &unauthorized),
            Err(OutputFault::StaleGrant)
        );
        assert_eq!(f.other.sent_count(), 0);
        assert_eq!(
            f.owner
                .reservations(&context(&f.project, &clock, &input, 0)),
            BTreeSet::from([ControllerCcAddress::absolute7(2, 75).unwrap()])
        );
        for (now, value, result) in [
            (0, 0.25, FeedbackOutcome::Sent(32)),
            (9, 0.25, FeedbackOutcome::Unchanged),
            (9, 0.5, FeedbackOutcome::Throttled),
            (10, 0.5, FeedbackOutcome::Sent(64)),
            (11, 0.75, FeedbackOutcome::Throttled),
            (20, 0.75, FeedbackOutcome::Sent(95)),
        ] {
            assert_eq!(
                f.owner
                    .publish_current(&context(&f.project, &clock, &input, now), &obs(value)),
                Ok(result)
            );
        }
        assert_eq!(
            f.port.sent_events(),
            [expected(75, 32), expected(75, 64), expected(75, 95)]
        );
        assert_eq!(f.other.sent_count(), 0);
        assert_eq!(
            f.owner
                .publish_current(&context(&f.project, &clock, &input, 19), &obs(0.1)),
            Err(OutputFault::UntrustedClock)
        );
        assert_eq!(f.port.sent_count(), 3);
    }

    #[test]
    fn self_input_echo_marker_is_not_success_and_only_changed_current_reference_sends() {
        let mut f = fixture();
        let clock = clock(&f.project, 100, 4);
        let input = input_grants(&[f.slot]);
        let observed =
            |value, cause| observation(&f.project, &clock, f.grant, f.mapping, value, cause);
        let ctx = |now| context(&f.project, &clock, &input, now);
        assert_eq!(
            f.owner.publish_current(
                &ctx(0),
                &observed(0.5, ReferenceCause::ControllerInput(f.mapping))
            ),
            Ok(FeedbackOutcome::InputEchoSuppressed)
        );
        assert_eq!(
            f.owner.grants[&f.slot].history[&f.mapping]
                .sent
                .as_ref()
                .map(|s| s.code),
            None
        );
        assert_eq!(
            f.owner
                .publish_current(&ctx(10), &observed(0.5, ReferenceCause::Independent)),
            Ok(FeedbackOutcome::InputEchoSuppressed)
        );
        assert_eq!(f.port.sent_count(), 0);
        assert_eq!(
            f.owner
                .publish_current(&ctx(11), &observed(0.25, ReferenceCause::Independent)),
            Ok(FeedbackOutcome::Sent(32))
        );
        assert_eq!(f.port.sent_events(), [expected(75, 32)]);
    }

    #[test]
    fn current_revision_generation_and_exact_new_subscription_reject_stale_work() {
        let mut f = fixture();
        let witness = clock(&f.project, 100, 4);
        let input = input_grants(&[f.slot]);
        let old = observation(
            &f.project,
            &witness,
            f.grant,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        apply(
            &mut f.project,
            ProjectOp::SetProjectName {
                name: "new revision".into(),
            },
        );
        let current = observation(
            &f.project,
            &witness,
            f.grant,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        let ctx = context(&f.project, &witness, &input, 0);
        assert_eq!(
            f.owner.publish_current(&ctx, &old),
            Err(OutputFault::StaleObservation)
        );
        let mut bad = current.clone();
        bad.generation = 9;
        assert_eq!(
            f.owner.publish_current(&ctx, &bad),
            Err(OutputFault::StaleObservation)
        );
        assert_eq!(f.port.sent_count(), 0);
        assert_eq!(
            f.owner.publish_current(&ctx, &current),
            Ok(FeedbackOutcome::Sent(64))
        );
        let newer = clock(&f.project, 101, 4);
        let ctx = context(&f.project, &newer, &input, 10);
        assert_eq!(
            f.owner.publish_current(&ctx, &current),
            Err(OutputFault::StaleObservation)
        );
        let mut replacement = MockBackend::new();
        let fresh = replacement.add_port(info("a"));
        let choices = f
            .owner
            .enumerate("mock", &replacement, f.project.baseline_identity())
            .unwrap();
        assert!(f.port.is_closed());
        assert!(!fresh.is_open());
        let new_id = f
            .owner
            .attach(f.slot, &choices[0], f.project.live(), &newer)
            .unwrap();
        assert_ne!(new_id, f.grant);
        let mut stale = current.clone();
        stale.clock = newer.clone();
        assert_eq!(
            f.owner.publish_current(&ctx, &stale),
            Err(OutputFault::StaleObservation)
        );
        assert_eq!(fresh.sent_count(), 0);
        let new = observation(
            &f.project,
            &newer,
            new_id,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        assert_eq!(
            f.owner.publish_current(&ctx, &new),
            Ok(FeedbackOutcome::Sent(64))
        );
        let changed = clock(&f.project, 102, 5);
        assert_eq!(
            f.owner
                .publish_current(&context(&f.project, &changed, &input, 20), &new),
            Err(OutputFault::StaleGrant)
        );
        assert!(fresh.is_closed());
        assert_eq!(fresh.sent_events(), [expected(75, 64)]);
    }

    #[test]
    fn cross_input_collision_and_duplicate_feedback_address_are_blocked_without_send() {
        let mut f = fixture();
        let master = ParameterTargetId::new(MASTER_FADER_RAW);
        let conflicting = mapping(&mut f.project, f.second, master, 75, 78);
        let witness = clock(&f.project, 100, 4);
        let input = input_grants(&[f.slot, f.second]);
        let obs = observation(
            &f.project,
            &witness,
            f.grant,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        let ctx = context(&f.project, &witness, &input, 0);
        assert_eq!(
            f.owner.publish_current(&ctx, &obs),
            Err(OutputFault::FeedbackCollision)
        );
        assert!(
            !f.owner
                .reservations(&ctx)
                .contains(&ControllerCcAddress::absolute7(2, 75).unwrap())
        );
        assert_eq!(f.port.sent_count(), 0);
        let only = input_grants(&[f.slot]);
        let ctx = context(&f.project, &witness, &only, 0);
        assert_eq!(
            f.owner.publish_current(&ctx, &obs),
            Ok(FeedbackOutcome::Sent(64))
        );
        // Two rows on one authenticated output must not fight for the
        // same explicit feedback address.
        let duplicate = mapping(&mut f.project, f.slot, master, 79, 75);
        let a = observation(
            &f.project,
            &witness,
            f.grant,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        let b = observation(
            &f.project,
            &witness,
            f.grant,
            duplicate,
            0.8,
            ReferenceCause::Independent,
        );
        let ctx = context(&f.project, &witness, &only, 10);
        assert_eq!(
            f.owner.publish_current(&ctx, &a),
            Err(OutputFault::FeedbackCollision)
        );
        assert_eq!(
            f.owner.publish_current(&ctx, &b),
            Err(OutputFault::FeedbackCollision)
        );
        // The old address is still reserved while the same current
        // input grant may receive a return from the prior accepted send.
        assert!(
            f.owner
                .reservations(&ctx)
                .contains(&ControllerCcAddress::absolute7(2, 75).unwrap())
        );
        let rearmed = BTreeMap::from([(f.slot, ControllerGrantId(999))]);
        let after = context(&f.project, &witness, &rearmed, 10);
        assert!(
            !f.owner
                .reservations(&after)
                .contains(&ControllerCcAddress::absolute7(2, 75).unwrap())
        );
        assert_eq!(f.port.sent_count(), 1);
        assert!(
            f.project
                .live()
                .control
                .controller_mappings
                .contains_key(&conflicting)
        );
    }

    #[test]
    fn failed_output_retires_only_affected_grant_and_cannot_poison_other_port() {
        let mut f = fixture();
        let witness = clock(&f.project, 100, 4);
        let second = f
            .owner
            .attach(f.second, &f.second_choice, f.project.live(), &witness)
            .unwrap();
        assert_ne!(second, f.grant);
        let inputs = input_grants(&[f.slot, f.second]);
        let a = observation(
            &f.project,
            &witness,
            f.grant,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        let b = observation(
            &f.project,
            &witness,
            second,
            f.second_mapping,
            1.0,
            ReferenceCause::Independent,
        );
        let ctx = context(&f.project, &witness, &inputs, 0);
        f.port.fail_next_send(DeviceError::StreamInvalidated);
        assert_eq!(
            f.owner.publish_current(&ctx, &a),
            Err(OutputFault::Backend(DeviceError::StreamInvalidated))
        );
        assert_eq!(f.port.sent_count(), 0);
        assert!(f.port.is_closed());
        assert!(!f.other.is_closed());
        assert_eq!(
            f.owner.publish_current(&ctx, &a),
            Err(OutputFault::StaleGrant)
        );
        assert_eq!(
            f.owner.publish_current(&ctx, &b),
            Ok(FeedbackOutcome::Sent(127))
        );
        assert_eq!(f.other.sent_events(), [expected(77, 127)]);
        assert!(f.owner.revoke(f.second));
        assert!(f.other.is_closed());
    }

    #[test]
    fn reverse_range_and_discrete_legal_codes_are_honest() {
        let mut c = controller();
        let a = slot(&mut c, "a");
        let stepped = target(&mut c, ValueKind::Stepped { steps: 5 }, None);
        let row = mapping(&mut c, a, stepped, 74, 75);
        let mut m = c.live().control.controller_mappings[&row].clone();
        let t = &c.live().control.targets[&stepped];
        assert_eq!(inverse_code(&m, t, 0.25), Ok(32));
        assert_eq!(inverse_code(&m, t, 0.5), Ok(64));
        assert_eq!(
            inverse_code(&m, t, 0.3),
            Err(OutputFault::UnprovenReference)
        );
        m.range = ControllerRange::new(0.75, 0.25).unwrap();
        assert_eq!(inverse_code(&m, t, 0.75), Ok(0));
        assert_eq!(inverse_code(&m, t, 0.5), Ok(64));
        assert_eq!(inverse_code(&m, t, 0.25), Ok(127));
        assert_eq!(
            inverse_code(&m, t, 0.0),
            Err(OutputFault::ValueOutsideRange)
        );
        assert_eq!(
            inverse_code(&m, t, f64::NAN),
            Err(OutputFault::ValueOutsideRange)
        );
    }

    #[test]
    fn capability_target_cannot_use_internal_observation_as_plugin_report() {
        let mut f = fixture();
        let plugin = target(
            &mut f.project,
            ValueKind::Continuous,
            Some(TargetCapability {
                param_id: 1,
                flags_bits: 0,
                min_value: 0.0,
                max_value: 1.0,
                default_value: 0.5,
            }),
        );
        let id = mapping(&mut f.project, f.slot, plugin, 79, 80);
        let witness = clock(&f.project, 100, 4);
        let input = input_grants(&[f.slot]);
        let obs = observation(
            &f.project,
            &witness,
            f.grant,
            id,
            0.5,
            ReferenceCause::Independent,
        );
        let ctx = context(&f.project, &witness, &input, 0);
        assert_eq!(
            f.owner.publish_current(&ctx, &obs),
            Err(OutputFault::UnprovenReference)
        );
        assert!(
            !f.owner
                .reservations(&ctx)
                .contains(&ControllerCcAddress::absolute7(2, 80).unwrap())
        );
        assert_eq!(f.port.sent_count(), 0);
    }

    #[test]
    fn equal_project_and_endpoint_metadata_do_not_reuse_a_foreign_catalog_choice() {
        let mut first = controller();
        let mut second = controller();
        let a = slot(&mut first, "equal");
        let b = slot(&mut second, "equal");
        assert_eq!(a, b);
        assert_eq!(first.live(), second.live());
        let mut first_backend = MockBackend::new();
        let mut second_backend = MockBackend::new();
        let first_port = first_backend.add_port(info("same"));
        let second_port = second_backend.add_port(info("same"));
        let mut first_owner = OutputOwner::default();
        let mut second_owner = OutputOwner::default();
        let first_choice = first_owner
            .enumerate("mock", &first_backend, first.baseline_identity())
            .unwrap()
            .remove(0);
        let second_choice = second_owner
            .enumerate("mock", &second_backend, second.baseline_identity())
            .unwrap()
            .remove(0);
        assert_eq!(first_choice.catalog, second_choice.catalog);
        assert_eq!(first_choice.info(), second_choice.info());
        let now = clock(&second, 100, 4);
        assert_eq!(
            second_owner.attach(b, &first_choice, second.live(), &now),
            Err(OutputFault::StaleSelection)
        );
        assert!(!first_port.is_open() && !second_port.is_open());
        assert!(
            second_owner
                .attach(b, &second_choice, second.live(), &now)
                .is_ok()
        );
        assert!(!first_port.is_open() && second_port.is_open());
    }

    #[test]
    fn ambiguous_output_identity_and_lost_source_do_not_create_permission() {
        let mut c = controller();
        let slot = slot(&mut c, "slot");
        let mut backend = MockBackend::new();
        let a = backend.add_port(info("duplicate"));
        let b = backend.add_port(info("duplicate"));
        let mut owner = OutputOwner::default();
        let choices = owner
            .enumerate("mock", &backend, c.baseline_identity())
            .unwrap();
        let witness = clock(&c, 100, 4);
        assert_eq!(
            owner.attach(slot, &choices[0], c.live(), &witness),
            Err(OutputFault::AmbiguousSelection)
        );
        assert!(!a.is_open());
        assert!(!b.is_open());
        let mut backend = MockBackend::new();
        let port = backend.add_port(info("unique"));
        let choices = owner
            .enumerate("mock", &backend, c.baseline_identity())
            .unwrap();
        owner.attach(slot, &choices[0], c.live(), &witness).unwrap();
        apply(
            &mut c,
            ProjectOp::RemoveControllerSource { source_id: slot },
        );
        let stale = clock(&c, 101, 4);
        owner.retire_stale(c.live(), &stale);
        assert!(port.is_closed());
        assert_eq!(
            owner.grants.keys().copied().collect::<Vec<_>>(),
            [] as [ControllerSourceId; 0]
        );
    }

    #[test]
    fn one_output_handle_cannot_be_granted_to_two_slots_and_disabled_row_does_not_send() {
        let mut f = fixture();
        let witness = clock(&f.project, 100, 4);
        assert_eq!(
            f.owner
                .attach(f.second, &f.first_choice, f.project.live(), &witness),
            Err(OutputFault::DuplicateEndpoint)
        );
        assert!(!f.other.is_open());
        let input = input_grants(&[f.slot]);
        let old = observation(
            &f.project,
            &witness,
            f.grant,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        let mut disabled = old.row.spec();
        disabled.enabled = false;
        apply(
            &mut f.project,
            ProjectOp::ReplaceControllerMapping {
                mapping_id: f.mapping,
                expected: old.row.clone(),
                spec: disabled,
            },
        );
        let ctx = context(&f.project, &witness, &input, 0);
        assert_eq!(
            f.owner.publish_current(&ctx, &old),
            Err(OutputFault::StaleObservation)
        );
        let current = observation(
            &f.project,
            &witness,
            f.grant,
            f.mapping,
            0.5,
            ReferenceCause::Independent,
        );
        assert_eq!(
            f.owner.publish_current(&ctx, &current),
            Err(OutputFault::Disabled)
        );
        assert_eq!(f.owner.reservations(&ctx), BTreeSet::new());
        assert_eq!(f.port.sent_count(), 0);
    }
}
