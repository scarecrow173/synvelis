use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use ruviform_audio_plugin_bridge::DispatchStage;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use synvelis_player::{CapabilityMeasurement, DispatchCycle, TimingPrecision};
use synvelis_project::ParameterTargetId;

use super::tim03_l1::{FixtureProbe, file_facts, runner_program, stage_fixture_sibling};

pub const COMMAND: &str = "mise run test-tim03-capability-matrix";
pub const SEAM: &str = "compose_routing_engine_with_out_of_process_and_boundaries";
pub const BACKEND: &str = "headless-production-l1";

pub struct Artifacts {
    pub runner: OsString,
    pub runner_path: PathBuf,
    pub runner_sha256: String,
    pub staged: PathBuf,
    pub staged_sha256: String,
}

impl Artifacts {
    pub fn resolve(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) -> Self {
        assert!(
            std::env::var_os("SYNVELIS_TIM03_L1_PLUGIN_DIR").is_none(),
            "runner must load the hash-verified sibling, not an inherited directory override"
        );
        let runner = runner_program(runner_env, runner_stem);
        let runner_path = PathBuf::from(&runner);
        let staged = stage_fixture_sibling(probe, &runner_path);
        let (_, runner_sha256) = file_facts(&runner_path);
        let (_, staged_sha256) = file_facts(&staged);
        assert_eq!(staged_sha256, probe.sha256);
        Self {
            runner,
            runner_path,
            runner_sha256,
            staged,
            staged_sha256,
        }
    }

    pub fn assert_unchanged(&self, probe: &FixtureProbe) {
        assert_eq!(file_facts(&self.runner_path).1, self.runner_sha256);
        assert_eq!(file_facts(&self.staged).1, self.staged_sha256);
        assert_eq!(file_facts(&probe.path).1, probe.sha256);
    }

    pub fn json(&self, probe: &FixtureProbe) -> Value {
        json!({
            "fixture": {"path": probe.path, "sha256": probe.sha256},
            "runner": {"path": self.runner_path, "sha256": self.runner_sha256},
            "staged_fixture": {"path": self.staged, "sha256": self.staged_sha256},
            "staged_hash_matches_fixture": self.staged_sha256 == probe.sha256,
        })
    }
}

pub fn git_sha(args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .expect("git is required for measurement provenance");
    assert!(output.status.success(), "git {args:?}: {:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

pub fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(value).unwrap()))
}

#[derive(Debug, PartialEq)]
pub struct DispatchedParameter {
    pub target: ParameterTargetId,
    pub call_start: u64,
    pub frame_offset: u32,
    pub project_frame: i64,
    pub value: Option<f64>,
    pub ledger_revision: u64,
}

pub fn dispatched_parameters(cycles: &[DispatchCycle]) -> Vec<DispatchedParameter> {
    cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .filter_map(|(target, observation)| {
            let DispatchStage::Dispatched {
                call_start,
                frame_offset,
            } = observation.stage
            else {
                return None;
            };
            Some(DispatchedParameter {
                target: *target,
                call_start,
                frame_offset,
                project_frame: observation.position.value(),
                value: observation.value.map(ruviform_plugin_core::ParamValue::get),
                ledger_revision: observation.revision,
            })
        })
        .collect()
}

pub fn emit(mut row: Value, measurement: &CapabilityMeasurement, precision: TimingPrecision) {
    let verdict = match measurement {
        CapabilityMeasurement::Pass(_) => "Pass",
        CapabilityMeasurement::Fail(reason) => {
            row["failure"] = json!(reason);
            "Fail"
        }
        CapabilityMeasurement::NotRun(reason) => {
            row["not_run"] = json!({"reason": reason});
            "NotRun"
        }
        CapabilityMeasurement::Unsupported { boundary, reason } => {
            row["unsupported"] = json!({"boundary": format!("{boundary:?}"), "reason": reason});
            "Unsupported"
        }
        CapabilityMeasurement::Unknown => "Unknown",
    };
    row["verdict"] = json!(verdict);
    row["precision"] = json!(format!("{precision:?}"));
    println!("tim03-capability-matrix {row}");
}
