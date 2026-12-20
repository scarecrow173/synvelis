//! Headless tests for the SYN-OBS-01 host logging integration (#81).
//!
//! `tracing::dispatcher::set_global_default` succeeds at most once per
//! process, so exactly one test — [`global_install_is_once_per_process`]
//! — exercises the global install path. Every other test uses the
//! disabled short-circuit or scoped `with_default` dispatches and never
//! touches global state.

use std::fs;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use ruviform_observability::logging::{
    LogFormat, LoggingConfig, RotationPeriod, SinkConfig, SinkDestination, SinkFailureMode,
    SinkKind, SpanEvents, build_logging,
};
use ruviform_observability::source::{
    MetricKind, MetricReader, ObservationScope, ObservationUnit, ReportingHint,
};
use ruviform_ui::BackendReport;

use synvelis_app::SynvelisApp;
use synvelis_app::logging::{
    CliOverrides, EnvOverrides, InstallState, LogSettings, SettingsError, install, parse_args,
    to_logging_config,
};

#[path = "common/obs_cases.rs"]
mod obs_cases;

fn temp_dir(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-log-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn backend() -> BackendReport {
    BackendReport::available("webview2", "test-1.0".to_string())
}

fn enabled_settings() -> LogSettings {
    LogSettings {
        enabled: true,
        ..LogSettings::default()
    }
}

fn file_sink(directory: PathBuf, failure_mode: SinkFailureMode) -> SinkConfig {
    SinkConfig {
        destination: SinkDestination::RollingFile {
            directory,
            filename_prefix: "test".to_owned(),
            filename_suffix: None,
            rotation: RotationPeriod::Daily,
            max_files: NonZeroUsize::new(2).unwrap(),
            queue_capacity: NonZeroUsize::new(64).unwrap(),
        },
        format: LogFormat::JsonLines,
        span_events: SpanEvents::NONE,
        filter: "info".to_owned(),
        failure_mode,
    }
}

#[test]
fn parse_args_accepts_all_logging_flag_forms() {
    let cli = parse_args(&args(&[
        "--log",
        "--log-file",
        "logs",
        "--log-format=jsonl",
    ]))
    .expect("parses");
    assert_eq!(cli.log, Some(None));
    assert_eq!(cli.log_file, Some(PathBuf::from("logs")));
    assert_eq!(cli.log_format.as_deref(), Some("jsonl"));

    let cli =
        parse_args(&args(&["--log=synvelis_app=debug", "--log-file=out/logs"])).expect("parses");
    assert_eq!(cli.log, Some(Some("synvelis_app=debug".to_owned())));
    assert_eq!(cli.log_file, Some(PathBuf::from("out/logs")));

    let cli = parse_args(&args(&["--log-format", "text"])).expect("parses");
    assert_eq!(cli.log_format.as_deref(), Some("text"));
}

#[test]
fn parse_args_rejects_unknown_args_and_missing_values() {
    assert_eq!(
        parse_args(&args(&["--verbose"])).unwrap_err(),
        SettingsError::UnknownArg("--verbose".to_owned())
    );
    assert_eq!(
        parse_args(&args(&["--log-file"])).unwrap_err(),
        SettingsError::MissingValue("--log-file")
    );
    assert_eq!(
        parse_args(&args(&["--log-format"])).unwrap_err(),
        SettingsError::MissingValue("--log-format")
    );
}

#[test]
fn resolve_defaults_to_disabled_and_install_is_off() {
    let settings =
        LogSettings::resolve(&CliOverrides::default(), &EnvOverrides::default()).expect("resolve");

    // OFF short-circuits before any subscriber is built — safe under
    // parallel tests and never touches the global dispatch.
    let host_log = install(&settings).expect("install off");
    let pass = !settings.enabled
        && to_logging_config(&settings).is_none()
        && host_log.state() == InstallState::Off
        && host_log.health().is_none()
        && host_log.degraded().is_empty();
    obs_cases::emit_case(
        "logging-default-disabled-off",
        &serde_json::json!({
            "enabled": false,
            "logging_config": "absent",
            "install_state": "Off",
            "health": "absent",
            "degraded": 0,
        }),
        &serde_json::json!({
            "enabled": settings.enabled,
            "logging_config": if to_logging_config(&settings).is_none() { "absent" } else { "present" },
            "install_state": format!("{:?}", host_log.state()),
            "health": if host_log.health().is_none() { "absent" } else { "present" },
            "degraded": host_log.degraded().len(),
        }),
        pass,
    );
    assert!(pass);
}

#[test]
fn resolve_applies_cli_over_env_over_defaults() {
    // env alone enables
    let env = EnvOverrides {
        log: Some("synvelis_app=warn".to_owned()),
        log_file: Some(PathBuf::from("env-logs")),
        log_format: Some("jsonl".to_owned()),
    };
    let env_settings = LogSettings::resolve(&CliOverrides::default(), &env).expect("resolve");

    // CLI beats env on every field
    let cli = CliOverrides {
        log: Some(Some("debug".to_owned())),
        log_file: Some(PathBuf::from("cli-logs")),
        log_format: Some("text".to_owned()),
    };
    let cli_settings = LogSettings::resolve(&cli, &env).expect("resolve");
    let pass = env_settings.enabled
        && env_settings.filter == "synvelis_app=warn"
        && env_settings.file_dir == Some(PathBuf::from("env-logs"))
        && env_settings.stderr_format == LogFormat::JsonLines
        && cli_settings.filter == "debug"
        && cli_settings.file_dir == Some(PathBuf::from("cli-logs"))
        && cli_settings.stderr_format == LogFormat::Text;
    obs_cases::emit_case(
        "logging-precedence-cli-over-env",
        &serde_json::json!({
            "env": {
                "enabled": true,
                "filter": "synvelis_app=warn",
                "file_dir": "env-logs",
                "stderr_format": "JsonLines",
            },
            "cli": {
                "filter": "debug",
                "file_dir": "cli-logs",
                "stderr_format": "Text",
            },
        }),
        &serde_json::json!({
            "env": {
                "enabled": env_settings.enabled,
                "filter": env_settings.filter,
                "file_dir": env_settings.file_dir.as_ref().map(|path| path.display().to_string()),
                "stderr_format": format!("{:?}", env_settings.stderr_format),
            },
            "cli": {
                "filter": cli_settings.filter,
                "file_dir": cli_settings.file_dir.as_ref().map(|path| path.display().to_string()),
                "stderr_format": format!("{:?}", cli_settings.stderr_format),
            },
        }),
        pass,
    );
    assert!(pass);
}

#[test]
fn resolve_enablement_rules() {
    let no_env = EnvOverrides::default();

    // bare --log → enabled, filter falls back to "info"
    let settings = LogSettings::resolve(
        &CliOverrides {
            log: Some(None),
            ..CliOverrides::default()
        },
        &no_env,
    )
    .expect("resolve");
    assert!(settings.enabled);
    assert_eq!(settings.filter, "info");

    // --log-file alone implies enabled
    let settings = LogSettings::resolve(
        &CliOverrides {
            log_file: Some(PathBuf::from("logs")),
            ..CliOverrides::default()
        },
        &no_env,
    )
    .expect("resolve");
    assert!(settings.enabled);

    // --log-format alone implies enabled
    let settings = LogSettings::resolve(
        &CliOverrides {
            log_format: Some("jsonl".to_owned()),
            ..CliOverrides::default()
        },
        &no_env,
    )
    .expect("resolve");
    assert!(settings.enabled);

    // empty SYNVELIS_LOG does not enable
    let settings = LogSettings::resolve(
        &CliOverrides::default(),
        &EnvOverrides {
            log: Some("   ".to_owned()),
            ..EnvOverrides::default()
        },
    )
    .expect("resolve");
    assert!(!settings.enabled);
}

#[test]
fn resolve_rejects_unknown_format() {
    let result = LogSettings::resolve(
        &CliOverrides {
            log_format: Some("xml".to_owned()),
            ..CliOverrides::default()
        },
        &EnvOverrides::default(),
    );
    assert_eq!(
        result.unwrap_err(),
        SettingsError::UnknownFormat("xml".to_owned())
    );
}

#[test]
fn to_logging_config_maps_sinks() {
    let disabled_config_absent = to_logging_config(&LogSettings::default()).is_none();

    let settings = LogSettings {
        enabled: true,
        filter: "synvelis_app=debug".to_owned(),
        stderr_format: LogFormat::Text,
        file_dir: Some(PathBuf::from("logs")),
        ..LogSettings::default()
    };
    let config = to_logging_config(&settings).expect("config");
    let stderr = config.sinks.first();
    let file = config.sinks.get(1);
    let rolling_dir_matches = matches!(
        file.map(|sink| &sink.destination),
        Some(SinkDestination::RollingFile { directory, .. }) if directory == &PathBuf::from("logs")
    );
    let stderr_matches = stderr.is_some_and(|sink| {
        matches!(sink.destination, SinkDestination::Stderr)
            && sink.format == LogFormat::Text
            && sink.filter == "synvelis_app=debug"
            && sink.failure_mode == SinkFailureMode::Required
    });
    let file_matches = file.is_some_and(|sink| {
        rolling_dir_matches
            && sink.format == LogFormat::JsonLines
            && sink.failure_mode == SinkFailureMode::BestEffort
    });
    let stderr_observed = stderr.map(|sink| {
        serde_json::json!({
            "destination": if matches!(sink.destination, SinkDestination::Stderr) { "stderr" } else { "other" },
            "format": format!("{:?}", sink.format),
            "filter": sink.filter.as_str(),
            "failure_mode": format!("{:?}", sink.failure_mode),
        })
    });
    let file_observed = file.map(|sink| {
        serde_json::json!({
            "directory_matches": rolling_dir_matches,
            "format": format!("{:?}", sink.format),
            "failure_mode": format!("{:?}", sink.failure_mode),
        })
    });
    let pass = disabled_config_absent && config.sinks.len() == 2 && stderr_matches && file_matches;
    obs_cases::emit_case(
        "logging-config-sink-mapping",
        &serde_json::json!({
            "disabled_config": "absent",
            "sinks": 2,
            "stderr": {"format": "Text", "filter": "synvelis_app=debug", "failure_mode": "Required"},
            "file": {"directory": "logs", "format": "JsonLines", "failure_mode": "BestEffort"},
        }),
        &serde_json::json!({
            "disabled_config": if disabled_config_absent { "absent" } else { "present" },
            "sinks": config.sinks.len(),
            "stderr": stderr_observed,
            "file": file_observed,
        }),
        pass,
    );
    assert!(pass);
}

#[test]
fn build_logging_reports_degraded_best_effort_sink() {
    // A best-effort file sink whose directory cannot be created (a
    // regular file blocks the path) must produce an explicit degraded
    // record while the required stderr sink still builds — never silent.
    let base = temp_dir("degraded");
    fs::create_dir_all(&base).unwrap();
    let blocker = base.join("blocker");
    fs::write(&blocker, "not a directory").unwrap();

    let config = LoggingConfig {
        sinks: vec![
            SinkConfig {
                destination: SinkDestination::Stderr,
                format: LogFormat::Text,
                span_events: SpanEvents::NONE,
                filter: "off".to_owned(),
                failure_mode: SinkFailureMode::Required,
            },
            file_sink(blocker.join("logs"), SinkFailureMode::BestEffort),
        ],
    };
    let built = build_logging(&config).expect("build");
    let degraded = built.degraded.first();
    // Only the surviving stderr sink has health counters.
    let surviving_sink_count = built.health.snapshot().sinks.len();
    let pass = built.degraded.len() == 1
        && degraded.is_some_and(|degraded| {
            degraded.sink_index == 1
                && degraded.kind == SinkKind::RollingFile
                && !degraded.reason.is_empty()
        })
        && surviving_sink_count == 1;
    obs_cases::emit_case(
        "logging-best-effort-sink-degraded-visible",
        &serde_json::json!({
            "degraded": 1,
            "sink_index": 1,
            "kind": "RollingFile",
            "reason": "nonempty",
            "surviving_sinks": 1,
        }),
        &serde_json::json!({
            "degraded": built.degraded.len(),
            "sink_index": degraded.map(|degraded| degraded.sink_index),
            "kind": degraded.map(|degraded| format!("{:?}", degraded.kind)),
            "reason_len": degraded.map(|degraded| degraded.reason.len()),
            "surviving_sinks": surviving_sink_count,
        }),
        pass,
    );
    assert!(pass);
    drop(built.guards);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn scoped_dispatch_writes_events_without_global_install() {
    // `with_default` scopes the dispatch to this call — the pattern GUI
    // windows/tests use so multi-window code never re-registers global
    // state.
    let dir = temp_dir("scoped");
    let config = LoggingConfig {
        sinks: vec![file_sink(dir.clone(), SinkFailureMode::Required)],
    };
    let built = build_logging(&config).expect("build");
    tracing::dispatcher::with_default(&built.dispatch, || {
        tracing::info!(marker = "syn-obs-01-scoped", "scoped event");
    });
    drop(built.guards);

    let snapshot = built.health.snapshot();
    let events_written = snapshot.sinks.first().map_or(0, |sink| sink.events_written);

    let contents: String = fs::read_dir(&dir)
        .expect("log dir exists")
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .collect();
    let marker_written = contents.contains("syn-obs-01-scoped");
    let pass = events_written >= 1 && marker_written;
    obs_cases::emit_case(
        "logging-scoped-dispatch-writes-file-event",
        &serde_json::json!({
            "events_written_min": 1,
            "marker_present": true,
        }),
        &serde_json::json!({
            "events_written": events_written,
            "marker_present": marker_written,
        }),
        pass,
    );
    assert!(pass);
    let _ = fs::remove_dir_all(&dir);
}

/// The one test that installs the global subscriber — keep it the only
/// enabled `install` call in this binary (and in the workspace's tests).
#[test]
fn global_install_is_once_per_process() {
    let settings = enabled_settings();
    let mut host_log = install(&settings).expect("install");
    let initial_state = host_log.state();
    let health = host_log.health().cloned().expect("health handle");

    // A second install in the same process never replaces the global
    // subscriber — its sinks are shut down and it reports the state.
    let second = install(&settings).expect("second install");
    let second_state = second.state();
    let second_health_absent = second.health().is_none();
    drop(second);

    // The app owner reports the attached outcome via syn.app.info.
    let mut app = SynvelisApp::new(backend());
    app.attach_logging(
        host_log.state(),
        host_log.health().cloned(),
        host_log.take_degraded(),
    );
    let degraded_empty = host_log.degraded().is_empty();
    let info = app.app_info();
    let sinks = info["logging"]["sinks"].as_array();
    let sink_count = sinks.map_or(0, Vec::len);
    let first_sink_kind = sinks
        .and_then(|sinks| sinks.first())
        .map(|sink| sink["kind"].as_str().unwrap_or("missing").to_owned());
    let info_degraded_empty = info["logging"]["degraded"]
        .as_array()
        .is_some_and(Vec::is_empty);

    // An event through the global dispatch reaches the sink — the
    // writer worker is asynchronous, so poll the health counters.
    tracing::info!("syn-obs-01 global event");
    for _ in 0..100 {
        if health.snapshot().sinks[0].events_written > 0 {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let events_written = health
        .snapshot()
        .sinks
        .first()
        .map_or(0, |sink| sink.events_written);
    let pass = initial_state == InstallState::Installed
        && second_state == InstallState::AlreadyInstalled
        && second_health_absent
        && degraded_empty
        && info["logging"]["state"] == "installed"
        && sink_count == 1
        && first_sink_kind.as_deref() == Some("stderr")
        && info_degraded_empty
        && events_written >= 1;
    obs_cases::emit_case(
        "logging-global-install-once-and-reports-health",
        &serde_json::json!({
            "initial_state": "Installed",
            "second_state": "AlreadyInstalled",
            "second_health": "absent",
            "app_state": "installed",
            "sinks": 1,
            "first_sink_kind": "stderr",
            "degraded": 0,
            "events_written_min": 1,
        }),
        &serde_json::json!({
            "initial_state": format!("{:?}", initial_state),
            "second_state": format!("{:?}", second_state),
            "second_health": if second_health_absent { "absent" } else { "present" },
            "app_state": info["logging"]["state"],
            "sinks": sink_count,
            "first_sink_kind": first_sink_kind,
            "degraded_empty": degraded_empty && info_degraded_empty,
            "events_written": events_written,
        }),
        pass,
    );
    assert!(pass);
    drop(host_log);
}

#[test]
fn observability_sources_describe_app_counters() {
    let app = SynvelisApp::new(backend());
    app.observability().record_intent();
    app.observability().record_intent();
    app.observability().record_intent_error();

    let sources = app.observability().sources();
    let source_count = sources.len();

    let mut reads = Vec::new();
    let mut descriptors_match = true;
    for source in sources {
        descriptors_match &= source.descriptor().kind == MetricKind::Counter;
        descriptors_match &= source.descriptor().unit == ObservationUnit::Count;
        descriptors_match &= source.descriptor().reporting == ReportingHint::SnapshotOnly;
        descriptors_match &= source.scope() == ObservationScope::Process;
        match source.reader() {
            MetricReader::Counter(reader) => {
                reads.push((source.descriptor().key, reader.read()));
            }
            _ => descriptors_match = false,
        }
    }
    let pass = source_count == 2
        && descriptors_match
        && reads
            == [
                ("synvelis.app.intents", 2),
                ("synvelis.app.intent_errors", 1),
            ];
    obs_cases::emit_case(
        "logging-observability-source-counters",
        &serde_json::json!({
            "sources": 2,
            "descriptors": "counter/count/snapshot/process",
            "reads": [
                ["synvelis.app.intents", 2],
                ["synvelis.app.intent_errors", 1],
            ],
        }),
        &serde_json::json!({
            "sources": source_count,
            "descriptors_match": descriptors_match,
            "reads": reads,
        }),
        pass,
    );
    assert!(pass);
}
