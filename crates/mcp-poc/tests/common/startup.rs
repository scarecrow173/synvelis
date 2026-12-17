//! Test-only diagnostics for the child's startup marker.

use std::io::{self, BufRead, BufReader, Read};
use std::process::ChildStderr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

pub(super) fn wait_control_port(stderr: ChildStderr) -> Result<u16, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let _ = tx.send(read_marker(&mut reader));
        // Keep draining after the one startup result, including after a
        // malformed marker. Session output must never fill the child's pipe.
        let _ = io::copy(&mut reader, &mut io::sink());
    });
    receive(&rx, Duration::from_secs(30))
}

fn receive(rx: &Receiver<Result<u16, String>>, timeout: Duration) -> Result<u16, String> {
    rx.recv_timeout(timeout).map_err(|error| match error {
        RecvTimeoutError::Timeout => "mcp-poc timed out waiting for control-port".to_owned(),
        RecvTimeoutError::Disconnected => "mcp-poc startup reader disconnected".to_owned(),
    })?
}

fn read_marker(reader: &mut impl BufRead) -> Result<u16, String> {
    // Never echo arbitrary stderr (e.g. paths or credentials) into CI.
    // Only classify prefixes emitted by cmd_serve and cap line storage.
    const LIMIT: u64 = 1024;
    let mut stage = "none identified";
    let mut line = Vec::new();
    let read_error = |e: io::Error| format!("mcp-poc stderr read failed ({})", e.kind());
    loop {
        line.clear();
        let n = reader
            .take(LIMIT)
            .read_until(b'\n', &mut line)
            .map_err(read_error)?;
        if n == 0 {
            return Err(format!(
                "mcp-poc stderr EOF before control-port; startup error: {stage}"
            ));
        }
        let clipped = n as u64 == LIMIT && !line.ends_with(b"\n");
        if let Some(raw) = line.strip_prefix(b"control-port=") {
            let value = raw
                .strip_suffix(b"\r\n")
                .or_else(|| raw.strip_suffix(b"\n"))
                .unwrap_or(raw);
            let port = std::str::from_utf8(value)
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|_| !clipped);
            return port.ok_or_else(|| "mcp-poc reported an unparsable control port".to_owned());
        }
        if line.starts_with(b"error: harness boot failed:") {
            stage = "harness boot";
        } else if line.starts_with(b"error: control listener bind failed:") {
            stage = "control listener bind";
        }
        if clipped {
            reader.skip_until(b'\n').map_err(read_error)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_after_overlong_binary_noise_accepts_crlf() {
        let mut bytes = vec![0xff; 1024];
        bytes.extend_from_slice(b"control-port=1\ncontrol-port=43521\r\n");
        assert_eq!(read_marker(&mut bytes.as_slice()).unwrap(), 43521);
    }

    #[test]
    fn eof_classifies_known_stage_without_echoing_stderr() {
        for (input, stage) in [
            ("error: harness boot failed: secret", "harness boot"),
            (
                "error: control listener bind failed: secret",
                "control listener bind",
            ),
            ("unknown secret", "none identified"),
        ] {
            assert_eq!(
                read_marker(&mut input.as_bytes()).unwrap_err(),
                format!("mcp-poc stderr EOF before control-port; startup error: {stage}")
            );
        }
    }

    #[test]
    fn actual_failed_boot_reports_stage_without_stderr_payload() {
        use std::process::{Command, Stdio};

        // The test executable is a regular file, not a project directory.
        let mut child = Command::new(super::super::BIN)
            .args(["serve", "--dir"])
            .arg(std::env::current_exe().unwrap())
            .args(["--control-port", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let result = wait_control_port(child.stderr.take().unwrap());
        assert!(!child.wait().unwrap().success());
        assert_eq!(
            result.unwrap_err(),
            "mcp-poc stderr EOF before control-port; startup error: harness boot"
        );
    }

    #[test]
    fn malformed_marker_is_distinct_from_timeout_and_eof() {
        assert_eq!(
            read_marker(&mut b"control-port=secret\n".as_slice()).unwrap_err(),
            "mcp-poc reported an unparsable control port"
        );
        assert!(read_marker(&mut b"control-port=31\r\r\n".as_slice()).is_err());
        let (_sender, rx) = mpsc::channel();
        assert_eq!(
            receive(&rx, Duration::ZERO).unwrap_err(),
            "mcp-poc timed out waiting for control-port"
        );
    }
}
