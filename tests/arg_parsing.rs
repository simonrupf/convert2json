// End-to-end tests for the command line argument handling of the
// binaries, covering what the in-process unit tests cannot: the
// wrappers that read `std::env::args_os()` and exit on errors.
// The `*q` tests are skipped when neither jaq nor jq is available.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!(
            "convert2json-integration-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, contents).unwrap();
        path
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(bin: &str, args: &[&str], stdin: Option<&[u8]>) -> Output {
    let mut command = Command::new(bin);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let mut child = command.spawn().unwrap();
    if let Some(stdin) = stdin {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(stdin).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        stdout(output),
        stderr(output)
    );
}

/// Returns "jaq" or "jq" if either is available, else `None`.
fn jq_program() -> Option<&'static str> {
    ["jaq", "jq"].into_iter().find(|program| {
        Command::new(program)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok()
    })
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_file() {
    let dir = TempDir::new("toml-file");
    let file = dir.write("one.toml", "i=1\n");
    let output = run(
        env!("CARGO_BIN_EXE_toml2json"),
        &[file.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), r#"{"i":1}"#);
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_stdin() {
    let output = run(env!("CARGO_BIN_EXE_toml2json"), &[], Some(b"i=1\n"));
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), r#"{"i":1}"#);
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_dash_reads_stdin() {
    let output = run(env!("CARGO_BIN_EXE_toml2json"), &["-"], Some(b"i=1\n"));
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), r#"{"i":1}"#);
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_dash_with_file_ignores_stdin() {
    let dir = TempDir::new("toml-dash-with-file");
    let file = dir.write("one.toml", "i=2\n");
    let output = run(
        env!("CARGO_BIN_EXE_toml2json"),
        &["-", file.to_str().unwrap()],
        Some(b"i=1\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), r#"{"i":2}"#);
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_missing_file() {
    let dir = TempDir::new("toml-missing");
    let missing = dir.path().join("missing.toml");
    let output = run(
        env!("CARGO_BIN_EXE_toml2json"),
        &[missing.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 3);
    assert!(
        stderr(&output).contains("Error opening file"),
        "stderr: {}",
        stderr(&output)
    );
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_help() {
    let output = run(env!("CARGO_BIN_EXE_toml2json"), &["--help"], None);
    assert_exit(&output, 0);
    assert!(stderr(&output).contains("Usage: toml2json"));
    assert!(stderr(&output).contains("TOML"));
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_directory() {
    let dir = TempDir::new("toml-directory");
    let output = run(
        env!("CARGO_BIN_EXE_toml2json"),
        &[dir.path().to_str().unwrap()],
        None,
    );
    assert_exit(&output, 3);
    assert!(
        stderr(&output).contains("is a directory"),
        "stderr: {}",
        stderr(&output)
    );
}

#[cfg(all(feature = "toml2json", unix))]
#[test]
fn toml2json_device_is_not_a_regular_file() {
    let output = run(env!("CARGO_BIN_EXE_toml2json"), &["/dev/null"], None);
    assert_exit(&output, 3);
    assert!(
        stderr(&output).contains("not a regular file"),
        "stderr: {}",
        stderr(&output)
    );
}

#[cfg(feature = "toml2json")]
#[test]
fn toml2json_double_dash_file() {
    let dir = TempDir::new("toml-double-dash");
    let file = dir.write("one.toml", "i=1\n");
    let output = run(
        env!("CARGO_BIN_EXE_toml2json"),
        &["--", file.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), r#"{"i":1}"#);
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_delimiter_with_file() {
    let dir = TempDir::new("csv-delimiter-file");
    let file = dir.write("sem.csv", "a;b\n1;2\n");
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &["-d", ";", file.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 0);
    // Key order is not stable (HashMap), so check both fields.
    assert!(
        stdout(&output).contains(r#""a":1"#),
        "stdout: {}",
        stdout(&output)
    );
    assert!(
        stdout(&output).contains(r#""b":2"#),
        "stdout: {}",
        stdout(&output)
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_attached_delimiter() {
    let dir = TempDir::new("csv-attached-delimiter");
    let file = dir.write("sem.csv", "a;b\n1;2\n");
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &["-d;", file.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 0);
    assert!(
        stdout(&output).contains(r#""a":1"#),
        "stdout: {}",
        stdout(&output)
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_delimiter_stdin() {
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &["--delimiter", ";"],
        Some(b"a;b\n1;2\n"),
    );
    assert_exit(&output, 0);
    assert!(
        stdout(&output).contains(r#""a":1"#),
        "stdout: {}",
        stdout(&output)
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_last_duplicate_wins_by_default() {
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &[],
        Some(b"id,status,status\nA-42,pending,approved\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!([{"id": "A-42", "status": "approved"}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_preserves_duplicates_in_column_order() {
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &["--preserve-duplicates"],
        Some(b"x,id, x,x\n1,A,true,3.5\n,B,two,two\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!([
            {"x": [1, true, 3.5], "id": "A"},
            {"x": ["", "two", "two"], "id": "B"}
        ]),
    );
}

#[cfg(feature = "cq")]
#[test]
fn cq_preserves_duplicates_before_filtering() {
    if jq_program().is_none() {
        eprintln!("skipping: neither jaq nor jq available");
        return;
    }
    let output = run(
        env!("CARGO_BIN_EXE_cq"),
        &["--preserve-duplicates", ".[0].status[1]"],
        Some(b"id,status,status\nA-42,pending,approved\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output).trim(), r#""approved""#);
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_no_trim_keeps_distinct_headers() {
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &["--preserve-duplicates", "--no-trim"],
        Some(b"id,status, status\nA-42,pending,approved\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!([{"id": "A-42", "status": "pending", " status": "approved"}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_missing_file() {
    let dir = TempDir::new("csv-missing");
    let missing = dir.path().join("missing.csv");
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &[missing.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 3);
}

#[cfg(feature = "yaml2json")]
#[test]
fn yaml2json_max_depth_with_file() {
    let dir = TempDir::new("yaml-max-depth-file");
    let file = dir.write("one.yaml", "a: 1\n");
    let output = run(
        env!("CARGO_BIN_EXE_yaml2json"),
        &["--max-depth", "5", file.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), r#"{"a":1}"#);
}

#[cfg(feature = "yaml2json")]
#[test]
fn yaml2json_equals_form_is_unknown() {
    let dir = TempDir::new("yaml-equals-form");
    let file = dir.write("one.yaml", "a: 1\n");
    let output = run(
        env!("CARGO_BIN_EXE_yaml2json"),
        &["--max-depth=5", file.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 9);
    assert!(
        stderr(&output).contains("unknown argument --max-depth=5"),
        "stderr: {}",
        stderr(&output)
    );
}

#[cfg(feature = "yaml2json")]
#[test]
fn yaml2json_stdin() {
    let output = run(
        env!("CARGO_BIN_EXE_yaml2json"),
        &["--max-depth", "5"],
        Some(b"a: 1\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), r#"{"a":1}"#);
}

#[cfg(feature = "tq")]
#[test]
fn tq_filter_and_file() {
    if jq_program().is_none() {
        eprintln!("skipping: neither jaq nor jq available");
        return;
    }
    let dir = TempDir::new("tq-filter-file");
    let file = dir.write("one.toml", "i=1\n");
    let output = run(
        env!("CARGO_BIN_EXE_tq"),
        &[".i", file.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), "1\n");
}

#[cfg(feature = "tq")]
#[test]
fn tq_args_positional_is_not_a_file() {
    if jq_program().is_none() {
        eprintln!("skipping: neither jaq nor jq available");
        return;
    }
    let dir = TempDir::new("tq-args-positional");
    let file = dir.write("one.toml", "i=1\n");
    let output = run(
        env!("CARGO_BIN_EXE_tq"),
        &["--args", ".i", file.to_str().unwrap()],
        Some(b"i=1\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output), "1\n");
}

#[cfg(feature = "tq")]
#[test]
fn tq_propagates_child_exit_codes() {
    if jq_program().is_none() {
        eprintln!("skipping: neither jaq nor jq available");
        return;
    }
    let bin = env!("CARGO_BIN_EXE_tq");
    // Usage error.
    let output = run(bin, &["--bogus"], Some(b"i=1\n"));
    assert_exit(&output, 2);
    // Compile error.
    let output = run(bin, &["missing"], Some(b"i=1\n"));
    assert_exit(&output, 3);
    // Runtime error.
    let output = run(bin, &[".s + 1"], Some(b"s=\"b\"\n"));
    assert_exit(&output, 5);
    // -e with a null result.
    let output = run(bin, &["-e", ".missing"], Some(b"i=1\n"));
    assert_exit(&output, 1);
}

#[cfg(feature = "tq")]
#[test]
fn tq_double_dash_missing_file() {
    if jq_program().is_none() {
        eprintln!("skipping: neither jaq nor jq available");
        return;
    }
    let dir = TempDir::new("tq-double-dash-missing");
    let missing = dir.path().join("missing.toml");
    let output = run(
        env!("CARGO_BIN_EXE_tq"),
        &[".i", "--", missing.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 3);
}
