use std::env;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn fln_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fln"))
}

fn run_with_stdin(args: &[&str], input: &str) -> Output {
    let mut child = fln_bin()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fln");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write stdin");
    child.wait_with_output().expect("wait fln")
}

fn temp_file(name: &str, content: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let path = env::temp_dir().join(format!("fln-cli-test-{nanos}-{name}"));
    fs::write(&path, content).expect("write temp file");
    path
}

#[test]
fn fmt_stdin_check_stdout_and_in_place() {
    // Stdin formatting.
    let out = run_with_stdin(&["fmt"], "{ b = 2; a = 1 }");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "{ b = 2; a = 1 }\n");

    // Stdin --check fails on unformatted input and passes on formatted input.
    let bad_check = run_with_stdin(&["fmt", "--check"], "{a=1}");
    assert!(!bad_check.status.success());
    assert!(String::from_utf8_lossy(&bad_check.stderr).contains("unformatted"));

    let good_check = run_with_stdin(&["fmt", "--check"], "{ a = 1 }\n");
    assert!(good_check.status.success());

    // In-place file formatting + --check + --stdout + --width.
    let file = temp_file("in_place.fln", "{   a=1;b=2  }");
    let out_stdout = fln_bin()
        .args(["fmt", "--stdout", "--width", "8"])
        .arg(&file)
        .output()
        .expect("run fmt --stdout");
    assert!(out_stdout.status.success());
    let wide = String::from_utf8_lossy(&out_stdout.stdout);
    assert!(
        wide.contains('\n') && wide.contains("  a = 1"),
        "got:\n{wide}"
    );

    let check_before = fln_bin()
        .args(["fmt", "--check"])
        .arg(&file)
        .output()
        .expect("check");
    assert!(!check_before.status.success());

    let fmt_in_place = fln_bin().args(["fmt"]).arg(&file).output().expect("fmt");
    assert!(fmt_in_place.status.success());
    assert_eq!(
        fs::read_to_string(&file).expect("read"),
        "{ a = 1; b = 2 }\n"
    );

    let check_after = fln_bin()
        .args(["fmt", "--check"])
        .arg(&file)
        .output()
        .expect("check");
    assert!(check_after.status.success());

    let _ = fs::remove_file(file);
}

#[test]
fn check_valid_invalid_strict_flick_and_limits() {
    let ok = run_with_stdin(&["check"], "App.Cfg { a = 1; ch = 'z' }");
    assert!(ok.status.success());

    // Multi-error recovery prints caret snippets.
    let bad = run_with_stdin(&["check"], "{\n  a = 010\n  b = 020\n}\n");
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("<stdin>:2:7"), "got:\n{stderr}");
    assert!(stderr.contains("^^^"), "got:\n{stderr}");

    // Strict Flick rejects > u64::MAX plain integers.
    let big_int = "170141183460469231731687303715884105727";
    let fln_ok = run_with_stdin(&["check"], big_int);
    assert!(fln_ok.status.success());
    let strict_err = run_with_stdin(&["check", "--strict-flick"], big_int);
    assert!(!strict_err.status.success());

    // Depth limit enforcement.
    let deep = run_with_stdin(&["check", "--max-depth", "2"], "[[[1]]]");
    assert!(!deep.status.success());

    // Input size limit is enforced before full buffering on both stdin and files.
    let big_stdin = run_with_stdin(
        &["check", "--max-input-size", "16"],
        "{ a = \"01234567890123456789\" }",
    );
    assert!(!big_stdin.status.success());
    assert!(
        String::from_utf8_lossy(&big_stdin.stderr).contains("exceeds limit"),
        "got: {}",
        String::from_utf8_lossy(&big_stdin.stderr)
    );

    let big_file = temp_file("too_big.fln", "{ a = \"01234567890123456789\" }");
    let big_file_out = fln_bin()
        .args(["check", "--max-input-size", "16"])
        .arg(&big_file)
        .output()
        .expect("check oversized file");
    assert!(!big_file_out.status.success());
    assert!(
        String::from_utf8_lossy(&big_file_out.stderr).contains("exceeds limit"),
        "got: {}",
        String::from_utf8_lossy(&big_file_out.stderr)
    );
    let _ = fs::remove_file(big_file);

    // Many errors in one string render linearly with shared LineIndex.
    let mut many_esc = String::with_capacity(4_002);
    many_esc.push('"');
    for _ in 0..2_000 {
        many_esc.push_str("\\q");
    }
    many_esc.push('"');
    let esc_out = run_with_stdin(&["check"], &many_esc);
    assert!(!esc_out.status.success());
    assert!(String::from_utf8_lossy(&esc_out.stderr).contains("<stdin>:1:2"));
}

#[test]
fn to_json_and_from_json_round_trip_and_errors() {
    let fln_src = r#"{ host = "localhost"; port = 8080; tags = ["a", "b"]; opt = None }"#;
    let to_json = run_with_stdin(&["to-json", "--compact"], fln_src);
    assert!(
        to_json.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&to_json.stderr)
    );
    let json_text = String::from_utf8_lossy(&to_json.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&json_text).expect("valid json");
    assert_eq!(parsed["host"], "localhost");
    assert_eq!(parsed["port"], 8080);
    assert_eq!(parsed["opt"], serde_json::Value::Null);

    let from_json = run_with_stdin(&["from-json", "--compact"], &json_text);
    assert!(
        from_json.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&from_json.stderr)
    );
    let fln_back = String::from_utf8_lossy(&from_json.stdout);
    assert!(
        fln_back.contains(r#"host = "localhost""#),
        "got: {fln_back}"
    );
    assert!(fln_back.contains("port = 8080"), "got: {fln_back}");

    // Invalid JSON fails cleanly.
    let bad_json = run_with_stdin(&["from-json"], "{ bad json");
    assert!(!bad_json.status.success());
    assert!(String::from_utf8_lossy(&bad_json.stderr).contains("invalid JSON"));

    // Arbitrary-precision BigInt outside u128 fails cleanly in `to-json` rather than turning into a string.
    let huge_big = run_with_stdin(&["to-json"], "1234567890123456789012345678901234567890n");
    assert!(!huge_big.status.success());
}
