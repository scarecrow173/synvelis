use super::{exit_code, project_dir, scratch, stdout_json};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn smf(format: u16, division: u16) -> Vec<u8> {
    let mut out = b"MThd\0\0\0\x06".to_vec();
    out.extend(format.to_be_bytes());
    out.extend(2u16.to_be_bytes());
    out.extend(division.to_be_bytes());
    out.extend(b"MTrk\0\0\0\x04\x0a\xff\x2f\x00Xtra\0\0\0\x03rawMTrk\0\0\0\x05\x92\x60\xff\x2f\0");
    out
}

fn command(project: &Path, selection: &str, origin: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_synvelis-cli"));
    c.args([
        "--format",
        "json",
        "project",
        "preview-native-smf",
        "--project",
    ])
    .arg(project)
    .args(["--selection", selection, "--origin", origin]);
    c
}

fn preview(project: &Path, file: &Path, selection: &str, origin: &str) -> Output {
    command(project, selection, origin)
        .stdin(fs::File::open(file).unwrap())
        .output()
        .unwrap()
}

// Names as well as bytes: a failed preview must not leave a sidecar or a
// staged snapshot even if HEAD remains unchanged.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut all = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let data = if path.is_dir() {
                dirs.push(path.clone());
                None
            } else {
                Some(fs::read(&path).unwrap())
            };
            all.insert(path.strip_prefix(root).unwrap().to_path_buf(), data);
        }
    }
    all
}

fn report(output: &Output) -> Value {
    let body = stdout_json(output);
    assert_eq!(exit_code(output), 0, "{body}");
    assert_eq!(body["project_revision"], 1);
    assert_eq!(body["result"]["saved_revision"], 1);
    assert_eq!(body["result"]["operation"], "preview-native-smf");
    body["result"].clone()
}

#[test]
fn native_preview_reports_exact_selected_file_and_clock_without_writing() {
    let bundle = project_dir("native-preview");
    let before = tree(&bundle);
    let file = scratch("native-preview-input").join("two.mid");
    fs::write(&file, smf(2, 0xe350)).unwrap();
    let run = || preview(&bundle, &file, "track:0", "absolute:-3:1:48000");
    let first = report(&run());
    assert_eq!(first, report(&run()));
    assert!(first.get("sample_grid").is_none());
    assert_eq!(
        first["original_digest"],
        "sha256:6616ae7bdb885420d8a4ad6b53c6a5b0983d63d2e871c641470f0250f5c30788"
    );
    assert_eq!(first["original_bytes"], 50);
    assert_eq!(first["division_raw"], 0xe350);
    assert_eq!(first["native_end_tick"], 10);
    assert_eq!(
        first["placement"]["anchor"]["value"],
        json!({"value":-3,"numerator":1,"denominator":48000})
    );
    assert_eq!(
        first["placement"]["extent"]["value"],
        json!({"value":10,"numerator":1001,"denominator":2_400_000})
    );
    let second = report(&preview(&bundle, &file, "track:1", "absolute:-3:1:48000"));
    assert_eq!(second["original_digest"], first["original_digest"]);
    assert_eq!(second["native_end_tick"], 2400);
    // 2400 native ticks at 80 ticks/frame and 30000/1001 fps = exactly 1.001 s.
    assert_eq!(
        second["placement"]["extent"]["value"],
        json!({"value":2400,"numerator":1001,"denominator":2_400_000})
    );
    assert_eq!(second["selection"], json!({"kind":"independent","track":1}));

    fs::write(&file, smf(2, 480)).unwrap();
    let musical = report(&preview(&bundle, &file, "track:1", "musical:-11"));
    assert_eq!(
        musical["original_digest"],
        "sha256:7c89e5e969c7afc221004d08a06c3bf4aa2702558c350b6acccf65a93a2cf7c4"
    );
    assert_eq!(
        musical["placement"],
        json!({"kind":"musical","anchor_tick":-11,"project_ppqn":960,"source_ppqn":480})
    );
    fs::write(&file, smf(1, 0xe350)).unwrap();
    let sync = report(&preview(&bundle, &file, "sync", "absolute:0:1:1"));
    assert_eq!(sync["selection"], json!({"kind":"synchronous"}));
    assert_eq!(sync["native_end_tick"], 2400);
    assert_eq!(tree(&bundle), before);
}

#[test]
fn native_preview_refuses_wrong_clock_selection_limit_and_nonexistent_bundle() {
    let bundle = project_dir("native-fail");
    let before = tree(&bundle);
    let root = scratch("native-fail-input");
    let file = root.join("input.mid");
    let too_large = {
        let mut bytes = smf(2, 480);
        bytes.extend(b"Test");
        let n = 1_048_577 - bytes.len() - 4;
        bytes.extend(u32::try_from(n).unwrap().to_be_bytes());
        bytes.resize(1_048_577, 0);
        bytes
    };
    // Exact boundary: same valid SMF + opaque chunk, one payload byte shorter.
    let mut exact = too_large.clone();
    exact.pop();
    let offset = smf(2, 480).len() + 4;
    let remaining = u32::try_from(exact.len() - offset - 4).unwrap();
    exact[offset..offset + 4].copy_from_slice(&remaining.to_be_bytes());
    fs::write(&file, exact).unwrap();
    let exact_report = report(&preview(&bundle, &file, "track:1", "musical:0"));
    assert_eq!(exact_report["original_bytes"], 1_048_576);
    assert_eq!(tree(&bundle), before);
    fs::write(&file, too_large).unwrap();
    let oversized = preview(&bundle, &file, "track:1", "musical:0");
    assert_eq!(exit_code(&oversized), 2);
    let failure = stdout_json(&oversized);
    assert_eq!(failure["error"]["code"], "cli.invalid-input");
    assert!(
        failure["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Limit(Input)")
    );
    assert!(failure["result"].is_null());
    assert_eq!(tree(&bundle), before);
    for (input, sel, origin, code) in [
        (smf(1, 480), "sync", "musical:0", 5),
        (smf(2, 480), "sync", "musical:0", 2),
        (smf(2, 480), "track:2", "musical:0", 2),
        (smf(2, 480), "track:1", "absolute:0:1:1", 2),
        (smf(2, 0xe350), "track:1", "musical:0", 2),
        (smf(1, 0xe350), "track:0", "absolute:0:1:1", 2),
        (smf(2, 0xe350), "track:1", "absolute:0:1:0", 2),
        (vec![], "track:1", "musical:0", 2),
    ] {
        fs::write(&file, input).unwrap();
        let out = preview(&bundle, &file, sel, origin);
        let env = stdout_json(&out);
        assert_eq!(exit_code(&out), code, "{env}");
        assert_eq!(env["status"], "failed");
        assert!(env["result"].is_null());
        assert_eq!(tree(&bundle), before);
    }
    let missing = root.join("missing");
    assert_eq!(
        exit_code(&preview(&missing, &file, "sync", "absolute:0:1:1")),
        2
    );
    assert!(!missing.exists());
}

#[test]
fn native_preview_distinguishes_unsupported_format_from_malformed_input() {
    let bundle = project_dir("native-capability");
    let before = tree(&bundle);
    let root = scratch("native-capability-input");
    let file = root.join("input.mid");
    // The unsupported input is a complete two-track file with only the
    // format word changed. Truncation of otherwise supported Format 2
    // is a structurally different failure.
    let unsupported = smf(3, 480);
    let mut malformed = smf(2, 480);
    malformed.pop().unwrap();

    for (bytes, exit, code, category, retry) in [
        (unsupported, 5, "cli.unsupported", "capability", "never"),
        (
            malformed,
            2,
            "cli.invalid-input",
            "validation",
            "after-correction",
        ),
    ] {
        fs::write(&file, bytes).unwrap();
        let out = preview(&bundle, &file, "track:1", "musical:0");
        let body = stdout_json(&out);
        assert_eq!(exit_code(&out), exit, "{body}");
        assert_eq!(body["status"], "failed");
        assert_eq!(body["error"]["code"], code);
        assert_eq!(body["error"]["category"], category);
        assert_eq!(body["error"]["retry"], retry);
        assert!(body["result"].is_null());
        assert_eq!(tree(&bundle), before);
    }
}

#[test]
fn native_preview_does_not_accept_a_file_path_from_an_operation() {
    let bundle = project_dir("native-no-path");
    let before = tree(&bundle);
    let out = command(&bundle, "track:1", "musical:0")
        .args(["--file", "not-an-input-capability.mid"])
        .output()
        .unwrap();
    assert_eq!(exit_code(&out), 2);
    assert_eq!(stdout_json(&out)["error"]["code"], "cli.usage");
    assert_eq!(tree(&bundle), before);
}

#[cfg(unix)]
#[test]
fn native_preview_propagates_an_unreadable_stdin_without_writing() {
    let bundle = project_dir("native-io-fail");
    let before = tree(&bundle);
    // An open directory descriptor is not readable as a byte stream.
    let out = preview(&bundle, &bundle, "track:1", "musical:0");
    assert_eq!(exit_code(&out), 9);
    assert_eq!(stdout_json(&out)["error"]["code"], "cli.setup-failed");
    assert_eq!(tree(&bundle), before);
}

#[test]
fn aborting_native_preview_with_pending_stdin_never_changes_the_bundle() {
    use std::io::Write as _;
    let bundle = project_dir("native-abort");
    let before = tree(&bundle);
    let mut child = command(&bundle, "track:1", "musical:0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Leave stdin open so the child cannot return a completed preview.
    let mut stdin = child.stdin.take().unwrap();
    // More than an ordinary pipe buffer: the child must actually drain the stream.
    stdin.write_all(&vec![0; 512 * 1024]).unwrap();
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert_eq!(out.stdout, [] as [u8; 0]);
    assert_eq!(tree(&bundle), before);
}

#[test]
fn native_preview_frame_grid_applies_one_floor_to_the_signed_absolute_time() {
    let bundle = project_dir("native-frame-grid");
    let before = tree(&bundle);
    let file = scratch("native-frame-grid-input").join("two.mid");
    fs::write(&file, smf(2, 0xe350)).unwrap();
    let run = |sel, origin| {
        command(&bundle, sel, origin)
            .args(["--sample-rate", "48000"])
            .stdin(fs::File::open(&file).unwrap())
            .output()
            .unwrap()
    };
    let first = report(&run("track:0", "absolute:-1:1:4800000"));
    let grid = &first["sample_grid"];
    assert_eq!(grid["sample_rate"], 48_000);
    assert_frame(&grid["start"], -1, 99, 100);
    // Independent arithmetic: 10 × 1001 × 48000 / 2400000 = 200.2.
    // Subtract 0.01 from the rational total, not from a rounded start.
    assert_frame(&grid["end"], 200, 19, 100);
    let second = report(&run("track:1", "absolute:0:1:1"));
    assert_eq!(second["original_digest"], first["original_digest"]);
    assert_eq!(second["native_end_tick"], 2400);
    assert_frame(&second["sample_grid"]["end"], 48_048, 0, 1);
    assert_eq!(tree(&bundle), before);
}

fn assert_frame(value: &Value, frame: i64, numerator: u64, denominator: u64) {
    assert_eq!(value["frame"], frame);
    let actual_num = value["fraction_numerator"].as_u64().unwrap();
    let actual_den = value["fraction_denominator"].as_u64().unwrap();
    assert!(actual_num < actual_den);
    assert_eq!(
        u128::from(actual_num) * u128::from(denominator),
        u128::from(numerator) * u128::from(actual_den)
    );
}

#[test]
fn native_preview_frame_grid_refuses_out_of_range_or_metrical_without_writing() {
    let bundle = project_dir("native-grid-failure");
    let before = tree(&bundle);
    let file = scratch("native-grid-failure-input").join("two.mid");
    fs::write(&file, smf(2, 0xe350)).unwrap();
    let run = |origin, rate| {
        command(&bundle, "track:1", origin)
            .args(["--sample-rate", rate])
            .stdin(fs::File::open(&file).unwrap())
            .output()
            .unwrap()
    };
    let overflow = run("absolute:9223372036854775807:1:48000", "48000");
    assert_eq!(exit_code(&overflow), 2);
    let rejected = stdout_json(&overflow);
    assert_eq!(rejected["error"]["code"], "cli.invalid-input");
    assert_eq!(
        rejected["error"]["message"],
        "native SMF frame coordinate out of range"
    );
    assert!(rejected["result"].is_null());
    assert_eq!(tree(&bundle), before);

    let bad_rate = run("absolute:0:1:1", "0");
    assert_eq!(stdout_json(&bad_rate)["error"]["code"], "cli.usage");
    assert_eq!(tree(&bundle), before);

    fs::write(&file, smf(2, 480)).unwrap();
    let metrical = run("musical:0", "48000");
    assert_eq!(exit_code(&metrical), 5);
    let rejected = stdout_json(&metrical);
    assert_eq!(rejected["error"]["code"], "cli.unsupported");
    assert!(rejected["result"].is_null());
    assert_eq!(tree(&bundle), before);
}
