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
        self.write_bytes(name, contents.as_bytes())
    }

    fn write_bytes(&self, name: &str, contents: &[u8]) -> PathBuf {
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

/// Runs `csv2json`, asserting success, and parses its stdout as JSON.
/// Key order is not stable (the results are `HashMap`s), so compare
/// parsed values rather than raw output.
#[cfg(feature = "csv2json")]
fn csv2json_json(args: &[&str], stdin: Option<&[u8]>) -> serde_json::Value {
    let output = run(env!("CARGO_BIN_EXE_csv2json"), args, stdin);
    assert_exit(&output, 0);
    serde_json::from_slice(&output.stdout).unwrap()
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

// Integration tests for how this project uses the csv crate: the
// `ReaderBuilder` wiring (delimiter/quote/escape/trim/flexible), the
// value type chosen for fields, duplicate-header handling in both
// modes, accumulating rows across files, and the exit/error behaviour
// of `parse_or_exit`. CSV syntax itself is covered by the csv crate.

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_infers_value_types() {
    assert_eq!(
        csv2json_json(
            &[],
            Some(b"i,u,f,b,s,e\n-1,18446744073709551615,1.5,true,hello,\n"),
        ),
        serde_json::json!([{
            "i": -1,
            "u": 18_446_744_073_709_551_615_u64,
            "f": 1.5,
            "b": true,
            "s": "hello",
            "e": "",
        }]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_trims_by_default_and_no_trim_preserves_whitespace() {
    let input: Option<&[u8]> = Some(b" a , b \n 1 , hello \n");
    assert_eq!(
        csv2json_json(&[], input),
        serde_json::json!([{"a": 1, "b": "hello"}]),
    );
    assert_eq!(
        csv2json_json(&["--no-trim"], input),
        serde_json::json!([{" a ": " 1 ", " b ": " hello "}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_trimmed_headers_are_duplicates() {
    let input: Option<&[u8]> = Some(b"a, a\n1,2\n");
    assert_eq!(csv2json_json(&[], input), serde_json::json!([{"a": 2}]),);
    assert_eq!(
        csv2json_json(&["--preserve-duplicates"], input),
        serde_json::json!([{"a": [1, 2]}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_custom_quote() {
    assert_eq!(
        csv2json_json(&["-q", "'"], Some(b"a,b\n'x,y',2\n")),
        serde_json::json!([{"a": "x,y", "b": 2}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_escape_disables_doubled_quotes() {
    // With an escape character, `\"` is an escaped quote...
    assert_eq!(
        csv2json_json(&["-E", "\\"], Some(b"a,b\n\"a\\\"b\",2\n")),
        serde_json::json!([{"a": "a\"b", "b": 2}]),
    );
    // ...and `""` no longer collapses to a single quote.
    assert_eq!(
        csv2json_json(&["-E", "\\"], Some(b"a,b\n\"a\"\"b\",2\n")),
        serde_json::json!([{"a": "a\"b\"", "b": 2}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_duplicate_headers_nonconsecutive() {
    let input: Option<&[u8]> = Some(b"a,b,a,a\n1,x,2,3\n");
    assert_eq!(
        csv2json_json(&[], input),
        serde_json::json!([{"a": 3, "b": "x"}]),
    );
    assert_eq!(
        csv2json_json(&["--preserve-duplicates"], input),
        serde_json::json!([{"a": [1, 2, 3], "b": "x"}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_multiple_files_append_in_order() {
    let dir = TempDir::new("csv-multiple-files");
    let first = dir.write("first.csv", "a,b\n1,2\n");
    let headers_only = dir.write("headers.csv", "a,b\n");
    let second = dir.write("second.csv", "x,y\n3,4\n");
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &[
            first.to_str().unwrap(),
            headers_only.to_str().unwrap(),
            second.to_str().unwrap(),
        ],
        None,
    );
    assert_exit(&output, 0);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!([{"a": 1, "b": 2}, {"x": 3, "y": 4}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_options_apply_to_every_file() {
    let dir = TempDir::new("csv-options-every-file");
    let first = dir.write("first.csv", "a;b\n1;2\n");
    let second = dir.write("second.csv", "a;b\n3;4\n");
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &["-d", ";", first.to_str().unwrap(), second.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 0);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!([{"a": 1, "b": 2}, {"a": 3, "b": 4}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_short_row_is_parse_error() {
    let output = run(env!("CARGO_BIN_EXE_csv2json"), &[], Some(b"a,b,c\n1,2\n"));
    assert_exit(&output, 1);
    assert!(output.stdout.is_empty());
    assert!(
        stderr(&output).contains("Error parsing input:"),
        "stderr: {}",
        stderr(&output)
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_extra_fields_are_ignored() {
    assert_eq!(
        csv2json_json(&[], Some(b"a,b\n1,2,3\n")),
        serde_json::json!([{"a": 1, "b": 2}]),
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_invalid_utf8_is_parse_error() {
    for args in [&[] as &[&str], &["--preserve-duplicates"]] {
        let output = run(env!("CARGO_BIN_EXE_csv2json"), args, Some(b"a,b\n1,\xff\n"));
        assert_exit(&output, 1);
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains("Error parsing input:"),
            "args {args:?}, stderr: {}",
            stderr(&output)
        );
    }
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_invalid_second_file_suppresses_output() {
    let dir = TempDir::new("csv-invalid-second-file");
    let good = dir.write("good.csv", "a,b\n1,2\n");
    let bad = dir.write_bytes("bad.csv", b"a,b\n1,\xff\n");
    let output = run(
        env!("CARGO_BIN_EXE_csv2json"),
        &[good.to_str().unwrap(), bad.to_str().unwrap()],
        None,
    );
    assert_exit(&output, 1);
    assert!(output.stdout.is_empty());
    assert!(
        stderr(&output).contains("Error parsing input:"),
        "stderr: {}",
        stderr(&output)
    );
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_help() {
    for flag in ["-h", "-?", "--help"] {
        let output = run(env!("CARGO_BIN_EXE_csv2json"), &[flag], None);
        assert_exit(&output, 0);
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains("Usage: csv2json"),
            "flag {flag}, stderr: {}",
            stderr(&output)
        );
        assert!(stderr(&output).contains("--no-trim"), "flag {flag}");
        assert!(
            stderr(&output).contains("--preserve-duplicates"),
            "flag {flag}"
        );
    }
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_invalid_option_values_exit_with_argument_parsing() {
    for (args, needle) in [
        (&["-d"][..], "associated value"),
        (&["-d", ";;"][..], "single byte"),
        (&["-d", "é"][..], "single byte"),
        (&["-q"][..], "associated value"),
    ] {
        let output = run(env!("CARGO_BIN_EXE_csv2json"), args, None);
        assert_exit(&output, 9);
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains(needle),
            "args {args:?}, stderr: {}",
            stderr(&output)
        );
    }
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_unknown_argument_exits_with_argument_parsing() {
    for (args, needle) in [
        (&["--bogus"][..], "unknown argument --bogus"),
        (&["--delimiter=;"][..], "unknown argument --delimiter=;"),
    ] {
        let output = run(env!("CARGO_BIN_EXE_csv2json"), args, None);
        assert_exit(&output, 9);
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains(needle),
            "args {args:?}, stderr: {}",
            stderr(&output)
        );
    }
}

#[cfg(feature = "csv2json")]
#[test]
fn csv2json_empty_and_header_only_inputs_are_empty_arrays() {
    assert_eq!(csv2json_json(&[], Some(b"")), serde_json::json!([]),);
    assert_eq!(csv2json_json(&[], Some(b"a,b\n")), serde_json::json!([]),);
}

#[cfg(feature = "cq")]
#[test]
fn cq_delimiter_applies_to_file_and_stdin() {
    if jq_program().is_none() {
        eprintln!("skipping: neither jaq nor jq available");
        return;
    }
    let dir = TempDir::new("cq-delimiter");
    let file = dir.write("sem.csv", "a;b\n1;2\n");
    let file_arg = file.to_str().unwrap();
    for args in [
        &["-d", ";", ".[0].a", file_arg][..],
        &[file_arg, ".[0].a", "-d", ";"][..],
    ] {
        let output = run(env!("CARGO_BIN_EXE_cq"), args, None);
        assert_exit(&output, 0);
        assert_eq!(stdout(&output).trim(), "1", "args: {args:?}");
    }
    let output = run(
        env!("CARGO_BIN_EXE_cq"),
        &["-d", ";", ".[0].a"],
        Some(b"a;b\n5;6\n"),
    );
    assert_exit(&output, 0);
    assert_eq!(stdout(&output).trim(), "5");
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
