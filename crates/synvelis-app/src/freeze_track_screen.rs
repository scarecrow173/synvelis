//! Selected-track Freeze presentation over the existing authoring and engine path.

use std::{cell::RefCell, rc::Rc};

use ruviform_ui::{
    WindowId,
    ipc::{ErrorBody, codes},
    view::{A11ySpec, ButtonSpec, ComponentSpec, ComponentVisualState, LabelSpec},
};
use serde_json::{Value, json};
use synvelis_player::EngineConfig;
use synvelis_project::{
    PlaybackContentRef, ProjectRevision, RoutingActivationReceipt, RoutingSourceMap, TrackId,
    controller::ProjectBaselineIdentity,
};
use synvelis_render::ExportJob;
use synvelis_workspace::SemanticTarget;

use crate::{
    SynvelisApp,
    app::LibraryImportBinding,
    control_route::AppControlRoute,
    engine::FrozenReadiness,
    freeze_track::FreezeApplyError,
    render_availability::{self, Runtime},
    screens::{key, main_view_id, main_view_instance, panel},
};

pub(crate) const OP: &str = "syn.arrangement.track-freeze.mounted";
const TARGET: &str = "synvelis.track-freeze.";
const FREEZE: &str = "track-freeze.apply";
const UNFREEZE: &str = "track-freeze.release";

pub(crate) fn owns_target(target: &str) -> bool {
    target.starts_with(TARGET)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Freeze,
    Unfreeze,
}

impl Action {
    const fn control(self) -> &'static str {
        match self {
            Self::Freeze => FREEZE,
            Self::Unfreeze => UNFREEZE,
        }
    }

    const fn wire(self) -> &'static str {
        match self {
            Self::Freeze => "freeze",
            Self::Unfreeze => "unfreeze",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Freeze => "Freeze Track",
            Self::Unfreeze => "Unfreeze",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Command {
    serial: u64,
    action: Action,
}

pub(crate) fn decode(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> Option<Command> {
    let serial = target.strip_prefix(TARGET)?;
    if serial.len() != 16 || params.is_some() {
        return None;
    }
    let serial = u64::from_str_radix(serial, 16).ok().filter(|n| *n != 0)?;
    let action = match (control, action) {
        (FREEZE, "freeze") => Action::Freeze,
        (UNFREEZE, "unfreeze") => Action::Unfreeze,
        _ => return None,
    };
    Some(Command { serial, action })
}

pub(crate) type Inbox = Rc<RefCell<Option<Delivery>>>;

pub(crate) struct Delivery {
    pub(crate) window: WindowId,
    pub(crate) generation: u32,
    pub(crate) command: Command,
}

#[derive(Clone, PartialEq, Eq)]
struct Mount(String, u32);

#[derive(PartialEq, Eq)]
struct Basis {
    mount: Mount,
    owner: ProjectBaselineIdentity,
    revision: ProjectRevision,
    track: TrackId,
    action: Action,
}

struct Offer {
    basis: Basis,
    serial: u64,
}

#[derive(Default)]
pub(crate) struct Screen {
    selection: Option<(ProjectBaselineIdentity, TrackId)>,
    counter: u64,
    offer: Option<Offer>,
    feedback: String,
}

fn selected_track(app: &SynvelisApp) -> Option<TrackId> {
    let project = app.workspace.session().project();
    let target = app
        .workspace
        .state(main_view_instance())
        .ok()?
        .object_selections
        .primary()?;
    let track = match target {
        SemanticTarget::Track(id) => id,
        SemanticTarget::Clip(id) => {
            project
                .lanes
                .get(&project.clips.get(&id)?.lane_id)?
                .track_id
        }
        _ => return None,
    };
    project.tracks.contains_key(&track).then_some(track)
}

fn label(id: &str, text: impl Into<String>) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(id),
        text: text.into(),
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn action_button(offer: &Offer) -> ComponentSpec {
    let action = offer.basis.action;
    ComponentSpec::Button(ButtonSpec {
        key: key(action.control()),
        label: action.label().into(),
        target: format!("{TARGET}{:016x}", offer.serial),
        action: action.wire().into(),
        params: None,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn local_bundle(app: &SynvelisApp) -> bool {
    app.bundle_path.is_some()
        && matches!(
            &app.library_import,
            LibraryImportBinding::LocalBundle(Some(_))
        )
}

fn configuration(app: &SynvelisApp) -> Option<EngineConfig> {
    app.control_route().map(|route| match route {
        AppControlRoute::Legacy(engine) => engine.freeze_engine_config(),
        AppControlRoute::Split(engine) => engine.freeze_engine_config(),
    })
}

fn runtime_label(
    session: &synvelis_workspace::ProjectSession,
    track: TrackId,
    frozen: bool,
    receipt: Option<&RoutingActivationReceipt>,
    map: Option<&RoutingSourceMap>,
    active: u64,
) -> String {
    match render_availability::runtime(session, receipt, map, active) {
        Runtime::Published(generation) => {
            format!("Published generation {generation}; awaiting active observation")
        }
        Runtime::Current(generation) => {
            if frozen
                && !map.is_some_and(|map| {
                    map.playback_bindings
                        .iter()
                        .any(|binding| binding.content == PlaybackContentRef::FrozenTrack(track))
                })
            {
                format!("Active graph {generation}; frozen track not routed")
            } else {
                format!("Active generation {generation}")
            }
        }
        Runtime::LastGood {
            revision,
            generation,
            ..
        } => {
            format!(
                "Last-good generation {generation}, revision {}; not current",
                revision.0
            )
        }
        Runtime::Unverified => {
            // An adapter-side preparation failure can occur before the
            // engine receives a build request. Its old map is still only
            // the observed previous revision, never the configured one.
            if let (Some(map), Some(receipt)) = (map, receipt)
                && map.project_id == session.project().project_id
                && map.project_revision.0 < session.revision().0
                && active != 0
                && map.generation == active
                && receipt.observed_active_generation == Some(active)
            {
                format!(
                    "Last-good generation {active}, revision {}; not current",
                    map.project_revision.0
                )
            } else {
                "Runtime not observed for this revision".into()
            }
        }
    }
}

fn runtime_labels(app: &SynvelisApp, track: TrackId) -> (String, String) {
    let session = app.workspace.session();
    let frozen = session.project().frozen_tracks.get(&track);
    let (readiness, runtime) = match app.control_route() {
        Some(AppControlRoute::Legacy(engine)) => (
            engine.track_frozen_readiness(track),
            engine.with_probe_bridge(|bridge| {
                let engine = bridge.engine();
                runtime_label(
                    session,
                    track,
                    frozen.is_some(),
                    engine.receipt(),
                    engine.source_map(),
                    engine.rt_status().active_generation,
                )
            }),
        ),
        Some(AppControlRoute::Split(engine)) => (
            engine.track_frozen_readiness(track),
            runtime_label(
                session,
                track,
                frozen.is_some(),
                engine.receipt().as_ref(),
                engine.source_map().as_ref(),
                engine.rt_status().active_generation,
            ),
        ),
        None => (None, "Runtime not observed".into()),
    };
    let state = match (frozen, readiness) {
        (None, _) => "Original".into(),
        (Some(binding), Some(FrozenReadiness::Verified(evidence)))
            if evidence.track == track && evidence.source_id == binding.artifact_source =>
        {
            if evidence.missing_originals.is_empty() {
                "Frozen — verified derivative".into()
            } else {
                format!(
                    "Frozen — verified derivative; original offline ({})",
                    evidence.missing_originals.len()
                )
            }
        }
        (Some(binding), Some(FrozenReadiness::Unavailable { source_id, error }))
            if source_id == binding.artifact_source =>
        {
            format!("Frozen — unavailable: {error}")
        }
        _ => "Frozen — derivative verification not observed".into(),
    };
    (state, runtime)
}

fn refusal(error: FreezeApplyError) -> ErrorBody {
    let message = match error {
        FreezeApplyError::OriginalOffline(ids) => {
            format!(
                "Unfreeze refused: original offline ({}). Restore original media and retry.",
                ids.len()
            )
        }
        FreezeApplyError::MutationUnavailable => {
            "Stop transport and recording before changing Freeze.".into()
        }
        FreezeApplyError::NoLocalBundle => "Freeze requires a local project bundle.".into(),
        FreezeApplyError::NotFrozen => "This track is not frozen.".into(),
        other => format!("Freeze operation refused: {other:?}"),
    };
    ErrorBody::new(codes::SERVICE_ERROR, message)
}

fn unavailable(message: &'static str) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

impl Screen {
    fn entries(&mut self, app: &SynvelisApp) -> Vec<ComponentSpec> {
        let Some(track) = selected_track(app) else {
            self.selection = None;
            self.offer = None;
            self.feedback.clear();
            return vec![label(
                "track-freeze.track",
                "Select an arrangement clip or track.",
            )];
        };
        let controller = app.workspace.session().controller();
        let selection = (controller.baseline_identity(), track);
        if self.selection.as_ref() != Some(&selection) {
            self.selection = Some(selection);
            self.offer = None;
            self.feedback.clear();
        }
        let project = controller.live();
        let action = if project.frozen_tracks.contains_key(&track) {
            Action::Unfreeze
        } else {
            Action::Freeze
        };
        let (state, runtime) = runtime_labels(app, track);
        let mut entries = vec![
            label(
                "track-freeze.track",
                format!("Track: {}", project.tracks[&track].name),
            ),
            label("track-freeze.state", state),
            label("track-freeze.runtime", runtime),
            label("track-freeze.feedback", self.feedback.clone()),
        ];
        let Some(mount) = app.freeze_mount() else {
            self.offer = None;
            return entries;
        };
        if !local_bundle(app) || (action == Action::Freeze && configuration(app).is_none()) {
            self.offer = None;
            entries.push(label(
                "track-freeze.availability",
                "Use a local bundle. A new Freeze also requires attached engine geometry.",
            ));
            return entries;
        }
        let basis = Basis {
            mount,
            owner: controller.baseline_identity(),
            revision: controller.live_revision(),
            track,
            action,
        };
        if self.offer.as_ref().is_none_or(|offer| offer.basis != basis) {
            self.offer = None;
            if let Some(serial) = self.counter.checked_add(1) {
                self.counter = serial;
                self.offer = Some(Offer { basis, serial });
            }
        }
        if let Some(offer) = &self.offer {
            entries.push(action_button(offer));
        }
        entries
    }

    fn apply(&mut self, app: &mut SynvelisApp, command: Command) -> Result<Value, ErrorBody> {
        let controller = app.workspace.session().controller();
        let Some(offer) = self.offer.as_ref().filter(|offer| {
            offer.serial == command.serial
                && offer.basis.action == command.action
                && Some(offer.basis.track) == selected_track(app)
                && Some(offer.basis.mount.clone()) == app.freeze_mount()
                && offer.basis.owner.matches(controller)
                && offer.basis.revision == controller.live_revision()
        }) else {
            return Err(unavailable(
                "The selected track or revision changed. Select the track again.",
            ));
        };
        let track = offer.basis.track;
        let job = ExportJob::new();
        let revision = match command.action {
            Action::Freeze => {
                let engine = configuration(app)
                    .ok_or_else(|| unavailable("Attach an engine before freezing a track."))?;
                app.freeze_track(track, engine, &job)
                    .map_err(refusal)?
                    .revision
            }
            Action::Unfreeze => app.unfreeze_track(track, &job).map_err(refusal)?,
        };
        self.feedback = format!(
            "{} committed at revision {}. Playback state is shown separately.",
            command.action.label(),
            revision.0
        );
        self.offer = None;
        Ok(json!({
            "status": "applied",
            "track_id": track.to_tagged(),
            "revision": revision.0,
            "frozen": command.action == Action::Freeze,
        }))
    }
}

impl SynvelisApp {
    fn freeze_mount(&self) -> Option<Mount> {
        self.ui
            .controls
            .view_state(&main_view_id())
            .and_then(|(window, generation, attached)| {
                window
                    .filter(|_| attached)
                    .map(|window| Mount(window.to_owned(), generation))
            })
    }

    pub(crate) fn track_freeze_projection(&self) -> ComponentSpec {
        let entries = self.track_freeze_screen.borrow_mut().entries(self);
        panel("track-freeze.panel", Some("Track Freeze"), entries)
    }

    pub(crate) fn call_track_freeze_screen(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(unavailable(
                "Use the mounted Arrangement Track Freeze control.",
            ));
        }
        let mount = self.freeze_mount();
        let Some(delivery) = self.track_freeze_inbox.borrow_mut().take_if(|delivery| {
            Some(delivery.window) == origin
                && mount == Some(Mount(delivery.window.to_string(), delivery.generation))
        }) else {
            return Err(unavailable(
                "Use the mounted Arrangement Track Freeze control.",
            ));
        };
        let mut screen = std::mem::take(self.track_freeze_screen.get_mut());
        let result = screen.apply(self, delivery.command);
        if let Err(error) = &result {
            screen.feedback.clone_from(&error.message);
        }
        *self.track_freeze_screen.get_mut() = screen;
        result
    }
}
