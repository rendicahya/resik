//! End-to-end tests that run the built resik.exe. Standard input is always
//! "n", so a child process can never be confirmed into real cleanup.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn resik(arguments: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_resik"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"n\n").unwrap();
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

#[test]
fn version() {
    let output = resik(&["--version"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), format!("resik {}\n", env!("CARGO_PKG_VERSION")));
}

#[test]
fn help() {
    let output = resik(&["-h"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("Usage:\n  resik\n  resik --dry-run\n  resik --dry-run --all\n"));
}

#[test]
fn usage_errors_go_to_stderr_with_exit_code_2() {
    let output = resik(&["--dryrun"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stderr(&output), "resik: Unknown option '--dryrun'. Did you mean --dry-run? See: resik --help\n");
    assert!(stdout(&output).is_empty());
}

#[test]
fn value_forms_reach_the_parser_unchanged() {
    for arguments in
        [&["--only", "no-such-a,no-such-b"][..], &["--only=no-such-a,no-such-b"], &["-o", "no-such-a,no-such-b"]]
    {
        let output = resik(arguments);
        assert_eq!(output.status.code(), Some(2));
        assert!(
            stderr(&output).starts_with("resik: Unknown target ID(s): no-such-a, no-such-b."),
            "{}",
            stderr(&output)
        );
    }
}

#[test]
fn bare_resik_refuses_the_picker_when_input_is_redirected() {
    // Input is redirected here, so no picker can open and nothing is analyzed.
    let output = resik(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stderr(&output),
        "resik: Interactive selection needs a terminal. Use --all or --only <id>[,<id>...]. See: resik --help\n"
    );
    assert!(stdout(&output).is_empty());
}

#[test]
fn cleanup_without_a_terminal_cleans_nothing() {
    // The catalog may be empty while targets are being ported; either way the
    // piped "n" must never lead to cleanup.
    let output = resik(&["--all"]);
    assert!(matches!(output.status.code(), Some(0) | Some(2)), "{}", stderr(&output));
    assert!(!stdout(&output).contains("Measured cache reduction"));
    // Output is redirected, so the analysis spinner never draws.
    assert!(!stdout(&output).contains('\r'), "{}", stdout(&output));
}
