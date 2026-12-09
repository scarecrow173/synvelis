use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const OUT_ENV: &str = "RUVIFORM_OBS_CASE_RESULTS_OUT";

struct Identity {
    consumer: String,
    lane_case_id: String,
    oracle: String,
    consumer_resolved_sha: String,
    ruviform_rev: String,
    tuple_contract: String,
    run_id: String,
    run_attempt: String,
}

fn write_state() -> &'static Mutex<bool> {
    static STATE: OnceLock<Mutex<bool>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(false))
}

fn required_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set when {OUT_ENV} is set"))
}

fn identity() -> Identity {
    Identity {
        consumer: required_env("RUVIFORM_OBS_CONSUMER_NAME"),
        lane_case_id: required_env("RUVIFORM_OBS_LANE_CASE_ID"),
        oracle: required_env("RUVIFORM_OBS_ORACLE"),
        consumer_resolved_sha: required_env("RUVIFORM_OBS_CONSUMER_RESOLVED_SHA"),
        ruviform_rev: required_env("RUVIFORM_OBS_RUVIFORM_REV"),
        tuple_contract: required_env("RUVIFORM_OBS_TUPLE_CONTRACT"),
        run_id: required_env("RUVIFORM_OBS_RUN_ID"),
        run_attempt: required_env("RUVIFORM_OBS_RUN_ATTEMPT"),
    }
}

pub fn emit_case(
    case_id: &str,
    expected: &serde_json::Value,
    observed: &serde_json::Value,
    pass: bool,
) {
    let Some(path) = std::env::var_os(OUT_ENV).filter(|path| !path.is_empty()) else {
        return;
    };
    let path = PathBuf::from(path);
    let identity = identity();
    let row = serde_json::json!({
        "kind": "consumer-obs-case-result",
        "schemaVersion": 1,
        "consumer": identity.consumer.as_str(),
        "lane_case_id": identity.lane_case_id.as_str(),
        "case_id": case_id,
        "oracle": identity.oracle.as_str(),
        "fixture_version": serde_json::Value::Null,
        "expected": expected,
        "observed": observed,
        "result": if pass { "pass" } else { "fail" },
        "run": {
            "runId": identity.run_id.as_str(),
            "runAttempt": identity.run_attempt.as_str(),
        },
        "tuple": {
            "ruviformRev": identity.ruviform_rev.as_str(),
            "consumerResolvedSha": identity.consumer_resolved_sha.as_str(),
            "contract": identity.tuple_contract.as_str(),
        },
    });
    let line = serde_json::to_string(&row).expect("encode OBS case result");
    let mut started = write_state().lock().expect("OBS case result write lock");
    let mut file = if *started {
        OpenOptions::new().create(true).append(true).open(&path)
    } else {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
    }
    .unwrap_or_else(|err| panic!("open OBS case result artifact {}: {err}", path.display()));
    writeln!(file, "{line}")
        .and_then(|()| file.flush())
        .unwrap_or_else(|err| panic!("write OBS case result artifact {}: {err}", path.display()));
    *started = true;
}
