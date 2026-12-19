//! Production Arrangement/ViewHost/Shell on GPUI `TestAppContext`. The
//! GPUI paints and routes simulated pointer input to mounted toolkit
//! buttons; this is not real OS input, native placement, pixels or ABI.

#![cfg(all(feature = "gpui-test", feature = "uitest"))]

use std::{cell::RefCell, rc::Rc, time::Duration};

use ruviform_ui::{
    BackendReport, DriverEvent, WindowId, WindowLifecycle, WindowSpec, ipc::Intent,
    view::ComponentKey,
};
use ruviform_ui_gpui::{GpuiObserver, SimulatedInput, ViewMount};
use ruviform_ui_test::{ScenarioTarget, TestApp};
use serde_json::json;
use synvelis_app::{
    MountSpec, NativeShell, PendingMount, SynvelisApp, main_view_id, main_view_targets,
    mount_main_view, mount_secondary_view, secondary_view_id, secondary_view_targets,
    uitest::SynvelisTestApp,
};
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, MusicalDuration, MusicalTick, PlaybackMapping,
    Project, ProjectOp, ProjectRevision, SourceFrame, SourceId, SourceRange, TimeAnchor, parse_smf,
    smf::{SmfClipNoteVelocityTarget, SmfNoteOccurrence},
};
use synvelis_workspace::{
    session::EnginePort,
    variant_diff::{BranchPin, NativeSmfCandidateCommand as Candidate, NativeSmfCandidateReceipt},
};

const RAW: &[u8] =
    b"MThd\0\0\0\x06\0\0\0\x01\x03\xc0MTrk\0\0\0\x0c\0\x93\x3c\x64\x30\x83\x3c\0\0\xff\x2f\0";

#[derive(Debug, PartialEq, Eq)]
struct Commit {
    revision: ProjectRevision,
    velocity: Option<u8>,
    linked_edited: bool,
}

type Commits = Rc<RefCell<Vec<Commit>>>;

struct EngineProbe {
    clip: ClipId,
    linked: ClipId,
    source: SourceId,
    commits: Commits,
}

impl EnginePort for EngineProbe {
    fn on_project_revision(&mut self, project: &Project, revision: ProjectRevision) {
        let document = &project.smf_documents[&self.source]
            .provenance
            .as_ref()
            .unwrap();
        assert_eq!(document.bytes, RAW);
        let edited = project.prepare_smf_clip_velocities(self.clip).unwrap();
        self.commits.borrow_mut().push(Commit {
            revision,
            velocity: edited.values().next().map(|value| value.velocity),
            linked_edited: project.smf_clip_note_velocities.contains_key(&self.linked),
        });
    }

    fn graph_builds(&self) -> u64 {
        self.commits.borrow().len().try_into().unwrap()
    }

    fn last_built_revision(&self) -> ProjectRevision {
        self.commits
            .borrow()
            .last()
            .map_or(ProjectRevision(0), |item| item.revision)
    }
}

fn apply(app: &mut SynvelisApp, op: ProjectOp) {
    let session = app.workspace_mut().session_mut();
    session.apply(op, session.revision()).unwrap();
}

fn candidate(app: &mut SynvelisApp, action: &Candidate) -> NativeSmfCandidateReceipt {
    let session = app.workspace().session();
    let owner = session.controller().baseline_identity();
    app.native_smf_candidate(&owner, session.revision(), action)
        .unwrap()
}

fn fixture() -> (SynvelisApp, Commits, ProjectRevision) {
    let bundle = std::env::temp_dir().join(format!(
        "synvelis-native-midi-branches-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "branch fixture".into()));
    app.project_new(bundle.to_str().unwrap(), Some("MIDI creative branches"))
        .unwrap();
    apply(
        &mut app,
        ProjectOp::ImportMidiSmf {
            document: parse_smf(RAW).unwrap(),
        },
    );
    apply(
        &mut app,
        ProjectOp::AddTrack {
            name: "Keys".into(),
        },
    );
    let track_id = *app
        .workspace()
        .session()
        .project()
        .tracks
        .keys()
        .next()
        .unwrap();
    apply(&mut app, ProjectOp::AddLane { track_id });
    let project = app.workspace().session().project();
    let lane_id = *project.lanes.keys().next().unwrap();
    let source_id = *project.midi_sources.keys().next().unwrap();
    for tick in [0, 960] {
        apply(
            &mut app,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Musical(MusicalTick::new(tick)),
                    extent: ClipExtent::Musical(MusicalDuration::new(960).unwrap()),
                },
                playback: ClipPlayback {
                    source_region: SourceRange::try_new(
                        SourceFrame::ZERO,
                        SourceFrame::new(960).unwrap(),
                    )
                    .unwrap(),
                    mapping: PlaybackMapping::Natural,
                },
            },
        );
    }
    let project = app.workspace().session().project();
    let clip = *project.clips.keys().next().unwrap();
    let linked = *project.clips.keys().next_back().unwrap();
    let binding = project
        .preview_smf_note_binding(
            source_id,
            SmfNoteOccurrence {
                track: 0,
                ordinal: 0,
            },
        )
        .unwrap();
    let NativeSmfCandidateReceipt::Forked(fork) = candidate(&mut app, &Candidate::Fork { clip })
    else {
        panic!("initial fork")
    };
    let revision = app.workspace().session().project().variant_sets[&fork.variant_set].branches
        [&fork.candidate]
        .content
        .revision();
    candidate(
        &mut app,
        &Candidate::EditVelocity {
            set: fork.variant_set,
            clip,
            candidate: BranchPin {
                branch: fork.candidate,
                revision,
            },
            target: SmfClipNoteVelocityTarget::from(&binding),
            velocity: 113,
        },
    );
    let commits = Rc::default();
    let session = app.workspace_mut().session_mut();
    let snapshot = session.revision();
    session.set_engine(Box::new(EngineProbe {
        clip,
        linked,
        source: source_id,
        commits: Rc::clone(&commits),
    }));
    (app, commits, snapshot)
}

struct Mounted {
    ui: GpuiObserver,
    adapter: Rc<RefCell<SynvelisTestApp>>,
    main: WindowId,
    sibling: WindowId,
}

impl Mounted {
    fn new(app: SynvelisApp) -> Self {
        let mut ui = GpuiObserver::new();
        let screen = app.main_screen_cell();
        let vcs = app.vcs_screen_cell();
        let automation = app.automation_screen_cell();
        let epochs = app.attach_epoch_allocator();
        let main_host = mount_main_view(&epochs, &screen.borrow()).unwrap();
        let sibling_host = mount_secondary_view(&epochs, &screen.borrow()).unwrap();
        let main = ui
            .driver_mut()
            .create_view_window(
                &WindowSpec::default(),
                ViewMount {
                    host: main_host,
                    theme: None,
                },
            )
            .unwrap();
        let sibling = ui
            .driver_mut()
            .create_view_window(
                &WindowSpec::default(),
                ViewMount {
                    host: sibling_host,
                    theme: None,
                },
            )
            .unwrap();
        let shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        let driver = ui.driver().clone();
        let adapter = SynvelisTestApp::new(
            shell,
            vec![
                PendingMount {
                    window: main,
                    view_id: main_view_id(),
                    targets: main_view_targets(),
                    spec_kind: MountSpec::Main,
                    attached: false,
                },
                PendingMount {
                    window: sibling,
                    view_id: secondary_view_id(),
                    targets: secondary_view_targets(),
                    spec_kind: MountSpec::Secondary,
                    attached: false,
                },
            ],
            screen,
            vcs,
            automation,
            Box::new(move |window, spec| driver.update_view(window, spec)),
        );
        let mut mounted = Self {
            ui,
            adapter: Rc::new(RefCell::new(adapter)),
            main,
            sibling,
        };
        mounted.settle();
        mounted
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            let adapter = self.adapter.clone();
            self.ui
                .settle(move |event, driver| adapter.borrow_mut().on_event(event, driver));
        }
    }

    fn has(&self, key: &str) -> bool {
        self.ui
            .observe(self.main)
            .expect("main GPUI view")
            .components
            .iter()
            .any(|component| component.key.0 == key)
    }

    fn pointer_click(&mut self, component: &str) {
        let view = self.ui.observe(self.main).expect("known owning view");
        let target = ScenarioTarget {
            window: self.main,
            view: view.view,
            attach_epoch: view.attach_epoch,
            generation: view.generation,
            component: None,
        };
        let frame = self.ui.inspect_frame(&target).expect("GPUI paint ledger");
        let key = ComponentKey::from(component);
        assert!(frame.clipped.contains_key(&key));
        self.ui
            .simulate(&frame, SimulatedInput::Click(key))
            .expect("simulated GPUI pointer");
        self.settle();
    }

    fn invoke(&mut self, key: &str) {
        assert!(self.has(key), "expected mounted button {key}");
        self.ui
            .try_invoke(self.main, &ComponentKey::from(key))
            .unwrap();
        self.settle();
    }

    fn capture_confirm(&mut self) -> Intent {
        self.ui
            .try_invoke(self.main, &ComponentKey::from("smf-branches.confirm"))
            .unwrap();
        let capture = Rc::new(RefCell::new(Vec::new()));
        let seen = capture.clone();
        let adapter = self.adapter.clone();
        // Capture a genuinely emitted mounted intent before the shell handles it.
        self.ui.settle(move |event, driver| match event {
            DriverEvent::Windowed {
                event: WindowLifecycle::Action(intent),
                ..
            } if intent.params["intent"]["control_id"] == "smf-branches.confirm" => {
                seen.borrow_mut().push(intent);
            }
            other => adapter.borrow_mut().on_event(other, driver),
        });
        let mut intents = capture.borrow_mut();
        assert_eq!(intents.len(), 1);
        intents.pop().unwrap()
    }

    fn deliver(&mut self, window: WindowId, intent: Intent) {
        self.adapter.borrow_mut().on_event(
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Action(intent),
            },
            self.ui.driver_mut(),
        );
        self.settle();
    }
}

#[test]
fn gpui_midi_candidate_compare_preview_cancel_and_adopt_stay_with_arrangement_owner() {
    let (app, commits, before) = fixture();
    let mut mounted = Mounted::new(app);
    mounted.pointer_click("smf-branches.open");
    mounted.pointer_click("smf-branches.clip.0");
    mounted.pointer_click("smf-branches.compare.0");
    assert!(mounted.has("variant-diff.semantic.detail.field.0"));
    mounted.invoke("smf-branches.preview");
    let delayed = mounted.capture_confirm();
    mounted.deliver(mounted.sibling, delayed.clone());
    mounted.deliver(
        mounted.main,
        Intent::new(
            "direct-wire",
            "syn.arrangement.smf-branches.action",
            json!({}),
        ),
    );
    assert!(commits.borrow().is_empty());

    mounted.invoke("smf-branches.cancel");
    assert!(!mounted.has("smf-branches.confirm"));
    mounted.deliver(mounted.main, delayed);
    assert!(commits.borrow().is_empty());
    mounted.invoke("smf-branches.preview");
    mounted.pointer_click("smf-branches.confirm");
    assert_eq!(
        *commits.borrow(),
        [Commit {
            revision: ProjectRevision(before.0 + 1),
            velocity: Some(113),
            linked_edited: false
        }]
    );

    mounted.invoke("project.undo");
    mounted.invoke("project.redo");
    assert_eq!(
        commits
            .borrow()
            .iter()
            .map(|entry| entry.velocity)
            .collect::<Vec<_>>(),
        [Some(113), None, Some(113)]
    );
    // Another clip exposes its own explicit fork and then add action.
    mounted.invoke("smf-branches.clip.1");
    mounted.invoke("smf-branches.fork");
    mounted.invoke("smf-branches.add");
    assert!(mounted.has("smf-branches.compare.1"));
    assert_eq!(commits.borrow().len(), 3);
}
