//! Actual local Git fixture shared by the GPUI and real native lanes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
use std::time::Duration;

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::view::ViewHost;
#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
use ruviform_ui::view::ViewSpec;
#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
use ruviform_ui::{DriverEvent, WindowDriver, WindowId, WindowLifecycle};
#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
use synvelis_app::{NativeShell, history_screen_spec};
use synvelis_app::{SynvelisApp, VcsScreenState, mount_vcs_history_view};
use synvelis_project::ProjectOp;
use synvelis_workspace::{VcsEquality, VcsHistoryView, VcsViewMode};

use super::{Screens, current, instance};

fn plain_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("local fixture git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct DiskProof {
    head: String,
    symbolic_head: Vec<u8>,
    index: Vec<u8>,
    staged: String,
    worktree: BTreeMap<PathBuf, Vec<u8>>,
}

pub(super) struct Fixture {
    dir: PathBuf,
    pub root: PathBuf,
    pub base: String,
    pub left: String,
    pub right: String,
    pub merge: String,
    pub disk: DiskProof,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn rename_save(app: &mut SynvelisApp, name: &str) {
    super::common::vcs::apply(app, ProjectOp::SetProjectName { name: name.into() });
    app.project_save().unwrap();
}

fn commit_tree(root: &Path, message: &str, parents: &[&str]) -> String {
    git(root, &["add", "-A"]);
    let tree = git(root, &["write-tree"]);
    let mut args = vec!["commit-tree", &tree, "-m", message];
    for parent in parents {
        args.extend(["-p", parent]);
    }
    git(root, &args)
}

fn scan_worktree(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path == root.join(".git") {
            continue;
        }
        let ty = entry.file_type().unwrap();
        if ty.is_dir() {
            scan_worktree(root, &path, out);
        } else {
            assert!(ty.is_file(), "ordinary fixture has only regular files");
            out.insert(
                path.strip_prefix(root).unwrap().to_owned(),
                fs::read(&path).unwrap(),
            );
        }
    }
}

pub(super) fn disk_proof(root: &Path) -> DiskProof {
    let mut worktree = BTreeMap::new();
    scan_worktree(root, root, &mut worktree);
    DiskProof {
        head: git(root, &["rev-parse", "HEAD"]),
        symbolic_head: fs::read(root.join(".git/HEAD")).unwrap(),
        index: fs::read(root.join(".git/index")).unwrap(),
        staged: git(root, &["ls-files", "--stage"]),
        worktree,
    }
}

impl Fixture {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let seq = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = synvelis_test_support::test_tmp_dir()
            .join(format!("syn-vcs-mounted-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dir = plain_path(&fs::canonicalize(dir).unwrap());
        let root = dir.join("repo");
        fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "--initial-branch=main"]);
        git(&root, &["config", "user.email", "fixture@test"]);
        git(&root, &["config", "user.name", "fixture"]);
        git(&root, &["config", "commit.gpgsign", "false"]);
        git(&root, &["config", "core.autocrlf", "false"]);
        git(&root, &["config", "filter.lfs.clean", "cat"]);
        git(&root, &["config", "filter.lfs.smudge", "cat"]);
        git(&root, &["config", "filter.lfs.process", ""]);
        git(&root, &["config", "filter.lfs.required", "false"]);
        let hooks = dir.join("no-hooks");
        fs::create_dir_all(&hooks).unwrap();
        git(
            &root,
            &[
                "config",
                "core.hooksPath",
                &hooks.to_string_lossy().replace('\\', "/"),
            ],
        );
        let bundle = root.join("proj");
        fs::create_dir_all(&bundle).unwrap();
        let mut app = super::common::vcs::app();
        app.project_new(bundle.to_str().unwrap(), Some("base"))
            .unwrap();
        let base = commit_tree(&root, "base", &[]);
        rename_save(&mut app, "left");
        let left = commit_tree(&root, "left", &[&base]);
        rename_save(&mut app, "right");
        let right = commit_tree(&root, "right", &[&base]);
        rename_save(&mut app, "merge");
        let merge = commit_tree(&root, "merge", &[&left, &right]);
        git(&root, &["update-ref", "refs/heads/main", &merge]);
        assert_eq!(
            git(&root, &["rev-list", "--parents", "-n", "1", "HEAD"]),
            format!("{merge} {left} {right}")
        );
        let disk = disk_proof(&root);
        Self {
            dir,
            root,
            base,
            left,
            right,
            merge,
            disk,
        }
    }

    pub fn app(&self) -> SynvelisApp {
        let mut app = super::common::vcs::app();
        app.project_open(self.root.join("proj").to_str().unwrap())
            .unwrap();
        assert!(app.vcs_backend().is_some());
        // Force a fresh live-only edit so any unrequested mutation or
        // save cannot masquerade as reading an identical committed file.
        super::common::vcs::apply(
            &mut app,
            ProjectOp::SetProjectName {
                name: "live-not-saved".into(),
            },
        );
        app
    }

    /// Controlled fixture-only ref update to simulate external history refresh.
    pub fn set_fixture_head(&self, oid: &str) {
        git(&self.root, &["update-ref", "refs/heads/main", oid]);
    }

    pub fn assert_disk(&self) {
        assert_eq!(
            disk_proof(&self.root),
            self.disk,
            "Git HEAD/index/worktree and all project files unchanged"
        );
    }

    pub fn assert_compare(&self, view: &VcsHistoryView, chosen: &str, mode: VcsViewMode) -> String {
        let selection = view.selection.as_ref().expect("immutable pair");
        assert_eq!(selection.before.label, &chosen[..12]);
        assert_eq!(selection.after.label, &self.merge[..12]);
        assert_ne!(selection.before.digest, selection.after.digest);
        assert_eq!(selection.view_mode, mode);
        let diff = selection.diff.as_ref().expect("computed current pair");
        assert_eq!(diff.overall, VcsEquality::Different);
        assert!(
            diff.changes
                .iter()
                .any(|change| change.domain == synvelis_project::diff::ComparisonDomain::Project)
        );
        diff.key_digest.clone()
    }
}

#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
pub(super) struct Product {
    pub shell: NativeShell,
    pub screens: Screens,
    pub view: String,
    pub inst: ViewInstanceId,
    pub window: WindowId,
    pub attached: bool,
    pub applied: VcsScreenState,
}

pub(super) fn prepare(
    app: &mut SynvelisApp,
) -> (String, ViewInstanceId, Screens, ViewHost, VcsScreenState) {
    let view = super::common::vcs::open(app);
    let inst = instance(&view);
    let screens = app.vcs_screen_cell();
    let state = current(&screens, inst);
    let host = mount_vcs_history_view(&app.attach_epoch_allocator(), inst, &state).unwrap();
    (view, inst, screens, host, state)
}

#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
impl Product {
    pub fn new(
        app: SynvelisApp,
        view: String,
        inst: ViewInstanceId,
        screens: Screens,
        window: WindowId,
        applied: VcsScreenState,
    ) -> Self {
        Self {
            shell: NativeShell::new(app, Duration::from_millis(16)).unwrap(),
            screens,
            view,
            inst,
            window,
            attached: false,
            applied,
        }
    }

    pub fn event(&mut self, event: DriverEvent, driver: &mut dyn WindowDriver) {
        let ready = matches!(&event,DriverEvent::Windowed{window,event:WindowLifecycle::Ready} if *window==self.window&&!self.attached);
        self.shell.handle(event, driver);
        if ready {
            self.shell
                .attach_view(driver, self.window, &self.view, &[])
                .unwrap();
            self.attached = true;
        }
        let now = current(&self.screens, self.inst);
        if self.attached && (ready || now != self.applied) {
            driver
                .update_mounted_window(self.window, history_screen_spec(&now))
                .unwrap();
            self.applied = now;
        }
    }

    pub fn observation(&self) -> (VcsHistoryView, ViewSpec) {
        (
            self.applied.view.clone().unwrap(),
            history_screen_spec(&self.applied),
        )
    }
}
