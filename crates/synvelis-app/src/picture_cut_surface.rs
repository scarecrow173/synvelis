//! Product panel over one typed, already analyzed Workspace cut review.
//! Native scans run detached from the app/session and enter only on completion.

use std::{
    cell::RefCell,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::mpsc::{self, Receiver, TryRecvError},
};

use ruviform_ui::{
    WindowId,
    ipc::{ErrorBody, codes},
    view::{A11ySpec, ButtonSpec, ComponentSpec, ComponentVisualState, TableSelectionSpec},
};
use serde_json::{Value, json};
use synvelis_project::{
    ProjectRevision, SourceId, SourceState, controller::ProjectBaselineIdentity,
    picture::PictureItem,
};
use synvelis_workspace::{
    ProjectSession,
    picture_cuts::{
        CutCandidateKey, CutError, CutReview, CutReviewPage, CutThreshold, NativeCutCancellation,
        NativeCutError, NativeCutResult,
    },
};

use crate::{
    app::{LibraryImportBinding, SynvelisApp, project_mutation_gate},
    screens::{key, main_view_id, panel},
};

pub(crate) const OP: &str = "syn.picture.cuts.action";
const PREFIX: &str = "synvelis.picture-cuts.";
const START: &str = "picture.cut_candidates.analyze";
const TABLE: &str = "picture.cut_candidates";
const ADOPT: &str = "picture.cut_candidates.adopt";
const NEXT: &str = "picture.cut_candidates.next";
const PREVIOUS: &str = "picture.cut_candidates.previous";

#[derive(Debug, Clone, Copy)]
enum Action {
    Analyze,
    Select(usize),
    Adopt,
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Command {
    stamp: u64,
    action: Action,
}

pub(crate) fn owns_target(target: &str) -> bool {
    target.starts_with(PREFIX)
}

/// Checks the shape of a `ViewHost` command only. The page and row must
/// still resolve through the owning session's immutable rendered page.
pub(crate) fn decode(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> Option<Command> {
    let (kind, hex) = target.strip_prefix(PREFIX)?.split_once('.')?;
    if hex.len() != 16
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let stamp = u64::from_str_radix(hex, 16).ok().filter(|n| *n != 0)?;
    let action = match (kind, control, action, params) {
        ("scan", START, "analyze", None) => Action::Analyze,
        ("page", TABLE, "select", Some(Value::Object(m))) if m.len() == 1 => {
            Action::Select(usize::try_from(m.get("row")?.as_u64()?).ok()?)
        }
        ("adopt", ADOPT, "adopt", None) => Action::Adopt,
        ("page", NEXT, "next", None) => Action::Next,
        ("page", PREVIOUS, "previous", None) => Action::Previous,
        _ => return None,
    };
    Some(Command { stamp, action })
}

/// One synchronous shell → service hop. The public wire op carries no
/// command/owner fields and cannot mint this app-private evidence.
pub(crate) type Inbox = Rc<RefCell<Option<Delivery>>>;
pub(crate) struct Delivery {
    pub(crate) window: WindowId,
    pub(crate) generation: u32,
    pub(crate) command: Command,
}

#[derive(Clone, PartialEq, Eq)]
struct Mount {
    window: String,
    generation: u32,
}

struct Live {
    review: CutReview,
    epoch: u64,
    viewport: Range<i64>,
    page: CutReviewPage,
    offset: usize,
    page_stamp: u64,
    selected: Option<(CutCandidateKey, usize, u64)>,
}

struct ScanOffer {
    baseline: ProjectBaselineIdentity,
    revision: ProjectRevision,
    source: SourceId,
    stamp: u64,
    spec: Rc<ComponentSpec>,
}

struct NativeTask {
    result: Receiver<Result<NativeCutResult, NativeCutError>>,
    epoch: u64,
    viewport: Range<i64>,
}

#[derive(Default)]
pub(crate) struct PictureCutSurface {
    live: Option<Live>,
    mount: Option<Mount>,
    stamp: u64,
    spec: Option<Rc<ComponentSpec>>,
    offer: Option<ScanOffer>,
    native_task: Option<NativeTask>,
    native_cancel: Option<NativeCutCancellation>,
    native_error: Option<NativeCutError>,
}

fn error(kind: &'static str, description: &'static str) -> ErrorBody {
    let mut error = ErrorBody::new(codes::INVALID_PARAMS, description);
    error.details = Some(json!({ "picture_cut": kind }));
    error
}

fn cut_error(cause: CutError) -> ErrorBody {
    match cause {
        CutError::Stale => error("stale", "Picture review changed; obtain a fresh review."),
        CutError::Selection => error("selection", "No valid picture cut selection."),
        CutError::Budget => error("budget", "Picture review budget exhausted."),
        CutError::Unknown => error(
            "unsupported",
            "No comparable picture evidence for this request.",
        ),
    }
}

fn stamp(next: &mut u64) -> Result<u64, CutError> {
    *next = next.checked_add(1).ok_or(CutError::Budget)?;
    Ok(*next)
}

fn target(kind: &str, stamp: u64) -> String {
    format!("{PREFIX}{kind}.{stamp:016x}")
}

fn button(id: &str, label: &str, target: String, action: &str) -> ComponentSpec {
    ComponentSpec::Button(ButtonSpec {
        key: key(id),
        label: label.to_owned(),
        target,
        action: action.to_owned(),
        params: None,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

impl Live {
    fn draw(&self) -> ComponentSpec {
        let mut table = self.page.view_spec().root;
        let page_target = target("page", self.page_stamp);
        if let ComponentSpec::Table(table) = &mut table {
            table.selection = Some(TableSelectionSpec {
                target: page_target.clone(),
            });
        }
        let mut children = vec![table];
        if self.offset > 0 {
            children.push(button(
                PREVIOUS,
                "Previous candidates",
                page_target.clone(),
                "previous",
            ));
        }
        if self.offset + self.page.rows().len() < self.page.total() {
            children.push(button(NEXT, "Next candidates", page_target, "next"));
        }
        if let Some((_, row, stamp)) = self.selected {
            children.push(button(
                ADOPT,
                &format!("Adopt candidate {} as Cue", self.offset + row + 1),
                target("adopt", stamp),
                "adopt",
            ));
        }
        panel(
            "picture.cut-review",
            Some("Picture cut candidates"),
            children,
        )
    }

    fn current(&self, session: &ProjectSession) -> bool {
        self.review.is_current(session.controller(), self.epoch)
    }

    fn navigate(
        &mut self,
        session: &ProjectSession,
        command: Command,
        serial: &mut u64,
    ) -> Result<Value, ErrorBody> {
        if self.page_stamp != command.stamp {
            return Err(cut_error(CutError::Stale));
        }
        match command.action {
            Action::Select(row) => {
                let key = self
                    .page
                    .rows()
                    .get(row)
                    .ok_or_else(|| cut_error(CutError::Selection))?
                    .key;
                self.selected = Some((key, row, stamp(serial).map_err(cut_error)?));
                Ok(json!({ "selected": row }))
            }
            action => {
                let limit = CutReviewPage::MAX_ROWS;
                let offset = match action {
                    Action::Next if self.offset + limit < self.page.total() => self.offset + limit,
                    Action::Previous if self.offset > 0 => self.offset - limit,
                    _ => return Err(cut_error(CutError::Selection)),
                };
                let page = self
                    .review
                    .review_page(session.controller(), self.epoch, &self.viewport, offset)
                    .map_err(cut_error)?;
                self.page_stamp = stamp(serial).map_err(cut_error)?;
                self.page = page;
                self.offset = offset;
                self.selected = None;
                Ok(json!({ "offset": offset }))
            }
        }
    }
}

impl Drop for PictureCutSurface {
    fn drop(&mut self) {
        self.retire_native();
    }
}

impl PictureCutSurface {
    fn retire_native(&mut self) {
        if let Some(cancel) = self.native_cancel.take() {
            cancel.cancel();
        }
        self.native_task = None;
    }

    pub(crate) fn clear(&mut self) {
        if self.native_task.is_some() {
            self.native_error = Some(NativeCutError::Cancelled);
        }
        self.retire_native();
        self.offer = None;
        self.live = None;
        self.spec = None;
        // Preserve the stamp counter: no old rendered token can be reused.
    }

    fn set(
        &mut self,
        session: &ProjectSession,
        review: CutReview,
        epoch: u64,
        viewport: Range<i64>,
    ) -> Result<(), CutError> {
        let page = review.review_page(session.controller(), epoch, &viewport, 0)?;
        let page_stamp = stamp(&mut self.stamp)?;
        self.live = Some(Live {
            review,
            epoch,
            viewport,
            page,
            offset: 0,
            page_stamp,
            selected: None,
        });
        self.render();
        Ok(())
    }

    fn scan_offer(&mut self, session: &ProjectSession) -> Option<Rc<ComponentSpec>> {
        if self.mount.is_none() || self.native_task.is_some() || self.live.is_some() {
            return None;
        }
        let controller = session.controller();
        if let Some(offer) = &self.offer
            && offer.baseline.matches(controller)
            && offer.revision == controller.live_revision()
        {
            return Some(Rc::clone(&offer.spec));
        }
        self.offer = None;
        let project = controller.live();
        let [PictureItem::Clip(clip)] = project.picture.as_ref()?.items.as_slice() else {
            return None;
        };
        if clip.vfr.is_some() {
            return None;
        }
        let digest = clip.asset_digest.to_string();
        let mut sources = project.sources.values().filter(|source| {
            source.state >= SourceState::Verified
                && source.asset_id == clip.asset_id
                && source.content_digest == digest
        });
        let source = sources.next()?.id;
        // Never guess between distinct sources that name the same asset.
        if sources.next().is_some() {
            return None;
        }
        let serial = stamp(&mut self.stamp).ok()?;
        let label = if self.native_error.is_some() {
            "Analysis unavailable; retry picture cut analysis"
        } else {
            "Analyze picture cut candidates"
        };
        let spec = Rc::new(button(START, label, target("scan", serial), "analyze"));
        self.offer = Some(ScanOffer {
            baseline: controller.baseline_identity(),
            revision: controller.live_revision(),
            source,
            stamp: serial,
            spec: Rc::clone(&spec),
        });
        Some(spec)
    }

    fn poll_native(&mut self, session: &ProjectSession) {
        let Some(task) = self.native_task.as_ref() else {
            return;
        };
        let result = match task.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(NativeCutError::WorkerUnavailable),
        };
        let Some(task) = self.native_task.take() else {
            return;
        };
        let installed = result.and_then(|result| {
            let review = result
                .finish(session.controller(), task.epoch)
                .map_err(NativeCutError::Review)?;
            self.set(session, review, task.epoch, task.viewport)
                .map_err(NativeCutError::Review)
        });
        if let Err(error) = installed {
            self.retire_native();
            self.native_error = Some(error);
        }
    }

    fn render(&mut self) {
        self.spec = self
            .mount
            .as_ref()
            .and(self.live.as_ref())
            .map(|live| Rc::new(live.draw()));
    }

    // Service's real attached generation, not the view id or generation
    // declared by arbitrary command params. A reattach drops old intents.
    pub(crate) fn project(
        &mut self,
        session: &ProjectSession,
        owner: Option<(&str, u32)>,
    ) -> Option<Rc<ComponentSpec>> {
        let mount = owner.map(|(w, generation)| Mount {
            window: w.to_owned(),
            generation,
        });
        // A native worker and its completed review belong to the window
        // generation that started it. Never drain an old receiver into a
        // newly attached owner, even if the project revision is unchanged.
        if self.mount != mount && self.native_cancel.is_some() {
            self.clear();
            self.native_error = None;
        }
        self.poll_native(session);
        if self
            .live
            .as_ref()
            .is_some_and(|live| !live.current(session))
        {
            self.clear();
        }
        if self.mount != mount {
            self.mount = mount;
            self.offer = None;
            if let Some(live) = &mut self.live {
                if let Ok(next) = stamp(&mut self.stamp) {
                    live.page_stamp = next;
                    live.selected = None;
                } else {
                    self.clear();
                }
            }
            self.render();
        }
        self.spec.clone()
    }

    fn apply(
        &mut self,
        session: &mut ProjectSession,
        delivery: &Delivery,
    ) -> Result<Value, ErrorBody> {
        let Some(live) = self.live.as_mut() else {
            return Err(cut_error(CutError::Stale));
        };
        if !live.current(session)
            || !self.mount.as_ref().is_some_and(|mount| {
                mount.generation == delivery.generation
                    && mount.window == delivery.window.to_string()
            })
        {
            return Err(cut_error(CutError::Stale));
        }
        let command = delivery.command;
        if matches!(command.action, Action::Adopt) {
            let selected = live
                .selected
                .filter(|(_, _, stamp)| *stamp == command.stamp);
            let Some((key, _, _)) = selected else {
                return Err(cut_error(CutError::Stale));
            };
            project_mutation_gate(session, "adopting a picture cut")?;
            let revision = session
                .accept_picture_cut_candidates(&live.review, live.epoch, &[key])
                .map_err(cut_error)?;
            self.clear();
            return Ok(json!({ "adopted": 1, "revision": revision.0 }));
        }
        let result = live.navigate(session, command, &mut self.stamp)?;
        self.render();
        Ok(result)
    }
}

impl SynvelisApp {
    /// Stages trusted typed picture-cut evidence. This bounded ingress
    /// is not a decoder: callers supply a real Workspace review anchored
    /// to the current project, analysis epoch and viewport.
    ///
    /// # Errors
    /// Stale review, unsupported viewport, or exhausted stamp space.
    pub fn install_picture_cut_review(
        &mut self,
        review: CutReview,
        epoch: u64,
        viewport: Range<i64>,
    ) -> Result<(), CutError> {
        let surface = self.picture_cut_surface.get_mut();
        surface.set(self.workspace.session(), review, epoch, viewport)?;
        surface.retire_native();
        surface.native_error = None;
        Ok(())
    }

    /// Start an owned native analysis of the current verified picture trim.
    /// The caller supplies the authorized media root. Media I/O and native
    /// decoding run on a detached non-RT worker; the ordinary projection pump
    /// uses `try_recv` and admits only a completed result. Replacing the request,
    /// changing the project or seeking retires the previous authority.
    ///
    /// # Errors
    /// Invalid review basis or viewport, or a worker could not be started.
    fn start_native_picture_cut_review(
        &mut self,
        media_root: PathBuf,
        source: SourceId,
        epoch: u64,
        rate: u32,
        threshold: CutThreshold,
        viewport: Range<i64>,
    ) -> Result<(), NativeCutError> {
        if viewport.is_empty() {
            return Err(NativeCutError::Review(CutError::Unknown));
        }
        let request = self
            .workspace
            .session()
            .prepare_native_picture_cuts(source, epoch, rate, threshold)
            .map_err(NativeCutError::Review)?;
        let surface = self.picture_cut_surface.get_mut();
        surface.clear();
        surface.native_error = None;
        let cancel = request.cancellation();
        let (tx, rx) = mpsc::channel();
        let _worker = std::thread::Builder::new()
            .name("picture-cut-review".to_owned())
            .spawn(move || {
                let _ = tx.send(request.run(&media_root));
            })
            .map_err(|_| NativeCutError::WorkerUnavailable)?;
        surface.native_cancel = Some(cancel);
        surface.native_task = Some(NativeTask {
            result: rx,
            epoch,
            viewport,
        });
        Ok(())
    }

    /// Invalidates a prior typed input before its decoder/seek owner
    /// changes, without modifying the project or touching the audio path.
    pub fn clear_picture_cut_review(&mut self) {
        self.picture_cut_surface.get_mut().clear();
    }

    pub(crate) fn picture_cut_projection(&self) -> Option<Rc<ComponentSpec>> {
        let main = main_view_id();
        let owner =
            self.ui
                .controls
                .view_state(&main)
                .and_then(|(window, generation, attached)| {
                    window.filter(|_| attached).map(|w| (w, generation))
                });
        let session = self.workspace.session();
        let mut surface = self.picture_cut_surface.borrow_mut();
        let projected = surface.project(session, owner);
        if projected.is_some()
            || !matches!(
                self.library_import,
                LibraryImportBinding::LocalBundle(Some(_))
            )
        {
            return projected;
        }
        surface.scan_offer(session)
    }

    pub(crate) fn call_picture_cut(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(error(
                "origin",
                "Picture actions only come from the attached review panel.",
            ));
        }
        let owner = self.ui.controls.view_state(&main_view_id());
        let mut inbox = self.picture_cut_inbox.borrow_mut();
        let Some(queued) = inbox.take_if(|action| {
            Some(action.window) == origin
                && owner.is_some_and(|(w, g, attached)| {
                    attached
                        && g == action.generation
                        && w == Some(action.window.to_string().as_str())
                })
        }) else {
            return Err(error(
                "origin",
                "Picture actions only come from the attached review panel.",
            ));
        };
        drop(inbox);
        if matches!(queued.command.action, Action::Analyze) {
            let session = self.workspace.session();
            let surface = self.picture_cut_surface.get_mut();
            let offer = surface
                .offer
                .as_ref()
                .filter(|offer| {
                    offer.stamp == queued.command.stamp
                        && offer.baseline.matches(session.controller())
                        && offer.revision == session.controller().live_revision()
                })
                .ok_or_else(|| cut_error(CutError::Stale))?;
            let source = offer.source;
            let epoch = offer.stamp;
            let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
                return Err(cut_error(CutError::Unknown));
            };
            self.start_native_picture_cut_review(
                ports.store.media_root().to_owned(),
                source,
                epoch,
                super::app::SEEK_MEDIA_RATE,
                CutThreshold::default(),
                i64::MIN..i64::MAX,
            )
            .map_err(|failure| match failure {
                NativeCutError::Review(cause) => cut_error(cause),
                _ => error("analysis", "Picture cut analysis could not start."),
            })?;
            return Ok(json!({ "analyzing": true }));
        }
        self.picture_cut_surface
            .get_mut()
            .apply(self.workspace.session_mut(), &queued)
    }
}
