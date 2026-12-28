//! Same-lock VST3 state fixtures for pre-start attach tests.

use std::{
    env, fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

/// RFDP v2 states accepted by `test_dynamic_params` while Activated.
pub mod dynamic_parameters {
    /// Original parameter IDs [0, 1].
    pub const SAME: [u8; 7] = *b"RFDP\x02\x01\x00";
    /// A successful restore replaces parameter 1 with parameter 2.
    pub const CHANGED: [u8; 7] = *b"RFDP\x02\x02\x00";
    /// Restore succeeds but the next explicit scan cannot read the catalog.
    pub const UNAVAILABLE: [u8; 7] = *b"RFDP\x02\x02\x01";

    /// A Single VST3 state has a component chunk and no controller chunk.
    #[must_use]
    pub fn single_blob(payload: [u8; 7]) -> Vec<u8> {
        let mut blob = 7_u32.to_le_bytes().to_vec();
        blob.extend_from_slice(&payload);
        blob.extend_from_slice(&0_u32.to_le_bytes());
        blob
    }
}

const GATE_DIR: &str = "RUVIFORM_FIXTURE_STATE_GATE_DIR";
const CHILD_CASE: &str = "SYNVELIS_VST3_RESTORE_CASE";

/// Which side reaches its deadline first while the ABI hook is blocked.
#[derive(Clone, Copy)]
pub enum RestoreFault {
    /// The host times out and tears down the unresponsive runner.
    Timeout,
    /// The component's 15-second barrier assertion aborts the runner.
    Crash,
}

impl RestoreFault {
    /// Only the post-handshake command deadline changes.
    #[must_use]
    pub const fn command_timeout(self) -> Duration {
        Duration::from_secs(match self {
            Self::Timeout => 3,
            Self::Crash => 30,
        })
    }
}

/// The fixture writes `armed` on entry to `setState` and waits for `go`.
#[derive(Clone)]
pub struct RestoreGate(PathBuf);

impl RestoreGate {
    /// Run one ignored test in a private process so other tests and their
    /// runners never inherit the gate. Initially all restores can proceed.
    ///
    /// # Panics
    /// If the exact test does not run to completion or setup fails.
    pub fn run(test: impl FnOnce(&Self)) {
        let thread = std::thread::current();
        let name = thread.name().expect("named libtest case");
        if env::var(CHILD_CASE).as_deref() == Ok(name) {
            let gate = Self(PathBuf::from(env::var_os(GATE_DIR).unwrap()));
            test(&gate);
            fs::write(gate.0.join("done"), name).unwrap();
            return;
        }

        let dir = crate::test_tmp_dir().join(format!(
            "sv-restore-{}-{:?}",
            std::process::id(),
            thread.id()
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("go"), []).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--ignored", "--exact", name, "--nocapture"])
            .env(CHILD_CASE, name)
            .env(GATE_DIR, &dir)
            .env("RUVIFORM_FIXTURE_STATE_GATE_PHASE", "restore")
            .stdout(Stdio::null())
            .status()
            .unwrap();
        let completed = fs::read_to_string(dir.join("done"));
        fs::remove_dir_all(dir).unwrap();
        assert!(
            status.success(),
            "restore probe {name} exited with {status}"
        );
        assert_eq!(completed.unwrap(), name);
    }

    /// # Panics
    /// If another restore could be mistaken for the upcoming qualification.
    pub fn assert_no_restore(&self) {
        assert!(!self.0.join("armed").try_exists().unwrap());
        assert!(self.0.join("go").is_file());
    }

    /// Consume the successful control's marker and withhold the next release.
    ///
    /// # Panics
    /// If the earlier restore did not enter the hook or the gate was closed.
    pub fn block_after_restore(&self) {
        let marker = self.0.join("armed");
        assert_eq!(fs::read(&marker).unwrap(), b"restore");
        fs::remove_file(marker).unwrap();
        fs::remove_file(self.0.join("go")).unwrap();
    }

    /// Verify a fresh entry while blocked, then admit subsequent restores.
    ///
    /// # Panics
    /// If the candidate failed before the hook or the barrier was released.
    pub fn release_after_fault(&self) {
        assert!(!self.0.join("go").try_exists().unwrap());
        let marker = self.0.join("armed");
        assert_eq!(fs::read(&marker).unwrap(), b"restore");
        fs::remove_file(marker).unwrap();
        fs::write(self.0.join("go"), []).unwrap();
    }
}
