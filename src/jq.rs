#![cfg(any(
    feature = "bsonq",
    feature = "cborq",
    feature = "cq",
    feature = "iq",
    feature = "msgq",
    feature = "plistq",
    feature = "tq",
    feature = "xq",
    feature = "yq"
))]
use super::{ArgError, Error, HELP_ARGS, exit, open_reader, stdin_reader};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, ErrorKind::NotFound};
use std::path::Path;
use std::process::{Child, Command, Stdio};

pub struct Jq {
    child: Child,
    program: String,
    files: Vec<OsString>,
    help_requested: bool,
}

/// The result of parsing the arguments for a jq wrapper: the
/// arguments to forward to jaq/jq, the files to read with the
/// converter, and whether a help flag was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedArgs {
    pub arguments: Vec<OsString>,
    pub files: Vec<OsString>,
    pub help_requested: bool,
}

/// jaq/jq options that take following values, which are forwarded
/// together with the option and never mistaken for files. Converter
/// options are not listed: `cq`/`yq` strip them with pico-args
/// before calling `parse_args_from`.
const SKIP_ARGS: &[(&str, usize)] = &[
    ("-f", 1),
    ("--from-file", 1),
    ("--slurpfile", 2),
    ("--rawfile", 2),
    ("--arg", 2),
    ("--argjson", 2),
    ("-L", 1),
    ("--library-path", 1),
    ("--indent", 1),
    ("--from", 1),
    ("--to", 1),
];

impl Jq {
    fn is_jq(&mut self) -> bool {
        self.program == "jq"
    }

    pub fn write<T>(&mut self, input: T)
    where
        T: Sized + Serialize,
    {
        if let Some(stdin) = self.child.stdin.as_mut() {
            if let Err(e) = serde_json::to_writer(stdin, &input) {
                if let Err(err) = self.wait() {
                    eprintln!("{}", err.message);
                    exit(err.exit_code);
                }
                eprintln!("Error serializing output: {e}");
                exit(Error::OutputSerialization as i32);
            }
        } else {
            eprintln!("Error opening {}'s STDIN for writing", self.program);
            let _ = self.wait();
            exit(if self.is_jq() {
                Error::JqPiping
            } else {
                Error::JaqPiping
            } as i32);
        }
    }

    fn wait(&mut self) -> Result<(), ArgError> {
        match self.child.wait() {
            Ok(status) => status_error(&self.program, status.code()),
            Err(e) => Err(ArgError {
                exit_code: if self.is_jq() {
                    Error::JqWaiting
                } else {
                    Error::JaqWaiting
                } as i32,
                message: format!("Error waiting on {}: {e}", self.program),
            }),
        }
    }

    /// Parses the arguments after the program name into the
    /// arguments to forward to jaq/jq, the converter input files
    /// and a help flag. Options with values are forwarded together
    /// with their values, so a value that happens to be an existing
    /// file is never mistaken for a converter input. After
    /// `--args`/`--jsonargs` all remaining arguments are forwarded
    /// as positional values.
    ///
    /// # Errors
    ///
    /// Returns an [`ArgError`] with [`Error::ArgumentParsing`] when
    /// an option expecting values is given fewer than required.
    fn parse_args_from<I, S>(args: I) -> Result<ParsedArgs, ArgError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut arguments: Vec<OsString> = vec![];
        let mut files: Vec<OsString> = vec![];
        let mut args_done = false;
        let mut args_mode = false;
        let mut help_requested = false;
        let mut skip = 0;
        let mut pending: Option<(&str, usize)> = None;
        let mut arguments_iter = args.into_iter().peekable();
        while let Some(arg) = arguments_iter.next() {
            let arg = arg.as_ref();
            if skip > 0 {
                skip -= 1;
                arguments.push(arg.to_os_string());
                continue;
            }
            // After --args/--jsonargs every remaining argument is a
            // positional value for jq, never an option or a file.
            if args_mode {
                arguments.push(arg.to_os_string());
                continue;
            }
            let text = if args_done { None } else { arg.to_str() };
            if let Some(text) = text {
                if HELP_ARGS.contains(&text) {
                    help_requested = true;
                    arguments.push(arg.to_os_string());
                    continue;
                }
                if text == "--" {
                    args_done = true;
                    continue;
                }
                if text == "--args" || text == "--jsonargs" {
                    args_mode = true;
                    arguments.push(arg.to_os_string());
                    continue;
                }
                if text == "--run-tests" {
                    // The filename is optional: only consume a
                    // following argument if there is one.
                    arguments.push(arg.to_os_string());
                    if arguments_iter.peek().is_some() {
                        skip = 1;
                    }
                    continue;
                }
                if let Some(&entry) = SKIP_ARGS.iter().find(|&&(name, _)| name == text) {
                    pending = Some((entry.0, entry.1));
                    skip = entry.1;
                    arguments.push(arg.to_os_string());
                    continue;
                }
            }
            if args_done || Path::new(arg).is_file() {
                files.push(arg.to_os_string());
            } else {
                arguments.push(arg.to_os_string());
            }
        }
        if let Some((name, required)) = pending.filter(|_| skip > 0) {
            return Err(ArgError {
                exit_code: Error::ArgumentParsing as i32,
                message: format!(
                    "Error: option {name} requires {required} argument{}",
                    if required == 1 { "" } else { "s" }
                ),
            });
        }
        Ok(ParsedArgs {
            arguments,
            files,
            help_requested,
        })
    }

    pub fn readers(&self) -> impl Iterator<Item = Box<dyn BufRead>> + use<> {
        let mut file_readers: Vec<Box<dyn BufRead>> = vec![];
        if self.help_requested {
            return file_readers.into_iter();
        }
        if self.files.is_empty() {
            file_readers.push(Box::new(stdin_reader()));
        } else {
            for file_name in &self.files {
                match open_reader(Path::new(file_name)) {
                    Ok(reader) => file_readers.push(reader),
                    Err(err) => {
                        eprintln!("{}", err.message);
                        exit(err.exit_code);
                    }
                }
            }
        }
        file_readers.into_iter()
    }
}

impl Jq {
    /// Spawns jaq (falling back to jq) with the given arguments
    /// after the program name. Any parse error is printed and the
    /// process exits with the error's exit code.
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let parsed = match Self::parse_args_from(args) {
            Ok(parsed) => parsed,
            Err(err) => {
                eprintln!("{}", err.message);
                exit(err.exit_code);
            }
        };
        let mut program = "jaq".to_string();
        let child = match Command::new(&program)
            .args(&parsed.arguments)
            .stdin(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                if NotFound == e.kind() {
                    program = "jq".to_string();
                    match Command::new(&program)
                        .args(&parsed.arguments)
                        .stdin(Stdio::piped())
                        .spawn()
                    {
                        Ok(child) => child,
                        Err(e) => {
                            eprintln!("Error calling {program}: {e}");
                            exit(Error::JqCalling as i32);
                        }
                    }
                } else {
                    eprintln!("Error calling {program}: {e}");
                    exit(Error::JaqCalling as i32);
                }
            }
        };
        Self {
            child,
            program,
            files: parsed.files,
            help_requested: parsed.help_requested,
        }
    }
}

impl Default for Jq {
    fn default() -> Self {
        Self::from_args(std::env::args_os().skip(1))
    }
}

/// Maps a child process exit code to an error, propagating the
/// child's own exit code so that callers see the same status as
/// when running jaq/jq directly (e.g. 1 for `-e` with a `false` or
/// `null` result). A missing code means the process was terminated
/// by a signal, which maps to [`Error::JqWaiting`] or
/// [`Error::JaqWaiting`].
fn status_error(program: &str, code: Option<i32>) -> Result<(), ArgError> {
    match code {
        Some(0) => Ok(()),
        Some(code) => Err(ArgError {
            exit_code: code,
            message: format!("Error: {program} exited with status {code}"),
        }),
        None => Err(ArgError {
            exit_code: if program == "jq" {
                Error::JqWaiting
            } else {
                Error::JaqWaiting
            } as i32,
            message: format!("Error waiting on {program}: terminated by signal"),
        }),
    }
}

impl Drop for Jq {
    fn drop(&mut self) {
        if let Err(err) = self.wait() {
            eprintln!("{}", err.message);
            exit(err.exit_code);
        }
    }
}

// Tests for the planned `Result`-returning `parse_args_from` interface:
//
// ```rust,ignore
// fn parse_args_from<I, S>(args: I) -> Result<ParsedArgs, ArgError>
// where
//     I: IntoIterator<Item = S>,
//     S: AsRef<OsStr>,
// ```
//
// The arguments are the ones after the program name. `ParsedArgs`
// carries the arguments to forward to jaq/jq, the files to read with
// the converter, and whether a help flag was given. These tests do
// not compile against the current `parse_args` yet; they are written
// first and the implementation follows in a separate commit.
#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;

    fn parse(arguments: &[&str]) -> Result<ParsedArgs, ArgError> {
        Jq::parse_args_from(arguments.iter().map(OsString::from))
    }

    fn expect_ok(arguments: &[&str]) -> ParsedArgs {
        parse(arguments).unwrap()
    }

    fn expect_err(arguments: &[&str]) -> ArgError {
        match parse(arguments) {
            Err(err) => err,
            Ok(_) => panic!("expected an ArgError for {arguments:?}"),
        }
    }

    fn strings(args: Vec<OsString>) -> Vec<String> {
        args.into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = env::temp_dir().join(format!(
                "convert2json-jq-tests-{}-{name}",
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
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_filter_and_existing_file() {
        let dir = TempDir::new("filter-and-file");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&[".i", file.to_str().unwrap()]);
        assert_eq!(strings(parsed.arguments), vec![".i".to_owned()]);
        assert_eq!(
            strings(parsed.files),
            vec![file.to_string_lossy().into_owned()]
        );
        assert!(!parsed.help_requested);
    }

    #[test]
    fn test_existing_file_before_filter() {
        let dir = TempDir::new("file-before-filter");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&[file.to_str().unwrap(), ".i"]);
        assert_eq!(strings(parsed.arguments), vec![".i".to_owned()]);
        assert_eq!(
            strings(parsed.files),
            vec![file.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn test_filter_only() {
        let parsed = expect_ok(&[".i"]);
        assert_eq!(strings(parsed.arguments), vec![".i".to_owned()]);
        assert_eq!(parsed.files, [] as [OsString; 0]);
        assert!(!parsed.help_requested);
    }

    #[test]
    fn test_missing_file_after_filter_is_forwarded() {
        // jq/jaq report missing input files themselves; propagating
        // their exit status is deferred, so this only pins that the
        // argument is not swallowed here.
        let parsed = expect_ok(&[".i", "missing"]);
        assert_eq!(
            strings(parsed.arguments),
            vec![".i".to_owned(), "missing".to_owned()]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_missing_file_alone_is_forwarded() {
        let parsed = expect_ok(&["missing"]);
        assert_eq!(strings(parsed.arguments), vec!["missing".to_owned()]);
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_help_flags() {
        for flag in HELP_ARGS {
            let parsed = expect_ok(&[flag]);
            assert!(parsed.help_requested, "flag {flag}");
            assert_eq!(strings(parsed.arguments), vec![flag.to_owned()]);
            assert_eq!(parsed.files, [] as [OsString; 0]);
        }
    }

    #[test]
    fn test_flags_forwarded() {
        let parsed = expect_ok(&["-n", "-c", ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec!["-n".to_owned(), "-c".to_owned(), ".i".to_owned()]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_option_with_value_forwarded() {
        let parsed = expect_ok(&["--indent", "2", ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec!["--indent".to_owned(), "2".to_owned(), ".i".to_owned()]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_option_value_that_is_existing_file_is_not_stolen() {
        let dir = TempDir::new("option-value-file");
        let file = dir.write("data.toml", "i=1\n");
        let parsed = expect_ok(&["--arg", "x", file.to_str().unwrap(), ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--arg".to_owned(),
                "x".to_owned(),
                file.to_string_lossy().into_owned(),
                ".i".to_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_library_path_forwarded() {
        let parsed = expect_ok(&["--library-path", "lib", ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--library-path".to_owned(),
                "lib".to_owned(),
                ".i".to_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_from_file_forwarded() {
        let dir = TempDir::new("from-file");
        let filter = dir.write("filter.jq", ".i");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&["-f", filter.to_str().unwrap(), file.to_str().unwrap()]);
        assert_eq!(
            strings(parsed.arguments),
            vec!["-f".to_owned(), filter.to_string_lossy().into_owned()]
        );
        assert_eq!(
            strings(parsed.files),
            vec![file.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn test_slurpfile_value_is_not_stolen() {
        let dir = TempDir::new("slurpfile");
        let file = dir.write("data.json", "[1]");
        let parsed = expect_ok(&["--slurpfile", "data", file.to_str().unwrap(), ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--slurpfile".to_owned(),
                "data".to_owned(),
                file.to_string_lossy().into_owned(),
                ".i".to_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_skip_consumes_help_like_value() {
        let parsed = expect_ok(&["--arg", "x", "--help"]);
        assert!(!parsed.help_requested);
        assert_eq!(
            strings(parsed.arguments),
            vec!["--arg".to_owned(), "x".to_owned(), "--help".to_owned()]
        );
    }

    #[test]
    fn test_double_dash_files() {
        let dir = TempDir::new("double-dash");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&[".i", "--", file.to_str().unwrap()]);
        assert_eq!(strings(parsed.arguments), vec![".i".to_owned()]);
        assert_eq!(
            strings(parsed.files),
            vec![file.to_string_lossy().into_owned()]
        );

        let parsed = expect_ok(&[".i", "--", "-h"]);
        assert!(!parsed.help_requested);
        assert_eq!(strings(parsed.arguments), vec![".i".to_owned()]);
        assert_eq!(strings(parsed.files), vec!["-h".to_owned()]);

        // A missing file after -- is a converter file, so readers()
        // reports it as a file opening error instead of forwarding
        // it to jq.
        let parsed = expect_ok(&[".i", "--", "missing"]);
        assert_eq!(strings(parsed.files), vec!["missing".to_owned()]);
    }

    #[test]
    fn test_converter_options_are_not_special() {
        // Converter options are stripped upstream by pico-args in
        // cq/yq; parse_args_from alone forwards them to jq.
        let parsed = expect_ok(&["--max-depth", "5", ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec!["--max-depth".to_owned(), "5".to_owned(), ".i".to_owned()]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_truncated_option() {
        let err = expect_err(&["--slurpfile", "data"]);
        assert_eq!(err.exit_code, Error::ArgumentParsing as i32);
        assert_eq!(
            err.message,
            "Error: option --slurpfile requires 2 arguments"
        );

        let err = expect_err(&["-f"]);
        assert_eq!(err.exit_code, Error::ArgumentParsing as i32);
        assert_eq!(err.message, "Error: option -f requires 1 argument");
    }

    #[cfg(unix)]
    #[test]
    fn test_non_utf8_argument_is_forwarded() {
        use std::os::unix::ffi::OsStringExt;
        let arg = OsString::from_vec(vec![0xff]);
        let parsed = Jq::parse_args_from([arg.clone()]).unwrap();
        assert_eq!(parsed.arguments, vec![arg]);
        assert_eq!(parsed.files, [] as [OsString; 0]);
        assert!(!parsed.help_requested);
    }

    // Tests for the `status_error` helper, which maps a child
    // process exit code to an `ArgError` instead of ignoring
    // non-zero statuses in `wait()`:

    // ```rust,ignore
    // fn status_error(program: &str, code: Option<i32>) -> Result<(), ArgError>
    // ```

    // `ExitStatus` cannot be fabricated, so the helper takes the
    // code only; these tests pass plain values, and the `#[cfg(unix)]`
    // tests below feed it real statuses from `sh`.

    #[test]
    fn test_status_zero_is_ok() {
        assert!(super::status_error("jaq", Some(0)).is_ok());
        assert!(super::status_error("jq", Some(0)).is_ok());
    }

    #[test]
    fn test_status_propagates_child_code() {
        for program in ["jaq", "jq"] {
            for code in [1, 2, 3, 5] {
                let err = super::status_error(program, Some(code)).unwrap_err();
                assert_eq!(err.exit_code, code, "program {program}, code {code}");
                assert_eq!(
                    err.message,
                    format!("Error: {program} exited with status {code}")
                );
            }
        }
    }

    #[test]
    fn test_status_without_code_maps_to_waiting() {
        let err = super::status_error("jq", None).unwrap_err();
        assert_eq!(err.exit_code, Error::JqWaiting as i32);
        assert_eq!(err.message, "Error waiting on jq: terminated by signal");

        let err = super::status_error("jaq", None).unwrap_err();
        assert_eq!(err.exit_code, Error::JaqWaiting as i32);
        assert_eq!(err.message, "Error waiting on jaq: terminated by signal");
    }

    #[cfg(unix)]
    fn exit_status_of(code: i32) -> std::process::ExitStatus {
        Command::new("sh")
            .arg("-c")
            .arg(format!("exit {code}"))
            .status()
            .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn test_real_exit_status_zero() {
        assert!(super::status_error("jaq", exit_status_of(0).code()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn test_real_exit_status_propagates() {
        for code in [1, 2, 3, 5] {
            let err = super::status_error("jq", exit_status_of(code).code()).unwrap_err();
            assert_eq!(err.exit_code, code);
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_real_exit_status_signal() {
        let status = Command::new("sh")
            .arg("-c")
            .arg("kill -TERM $$")
            .status()
            .unwrap();
        assert_eq!(status.code(), None);
        let err = super::status_error("jaq", status.code()).unwrap_err();
        assert_eq!(err.exit_code, Error::JaqWaiting as i32);
    }

    #[test]
    fn test_args_positionals_are_not_files() {
        let dir = TempDir::new("args-positionals");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&["--args", ".i", file.to_str().unwrap()]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--args".to_owned(),
                ".i".to_owned(),
                file.to_string_lossy().into_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_jsonargs_positionals_are_not_files() {
        let dir = TempDir::new("jsonargs-positionals");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&["--jsonargs", ".i", file.to_str().unwrap()]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--jsonargs".to_owned(),
                ".i".to_owned(),
                file.to_string_lossy().into_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_file_before_args_is_still_a_file() {
        let dir = TempDir::new("file-before-args");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&[".i", file.to_str().unwrap(), "--args", "x"]);
        assert_eq!(
            strings(parsed.arguments),
            vec![".i".to_owned(), "--args".to_owned(), "x".to_owned()]
        );
        assert_eq!(
            strings(parsed.files),
            vec![file.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn test_args_consumes_help_like_positional() {
        let parsed = expect_ok(&["--args", "--help"]);
        assert!(!parsed.help_requested);
        assert_eq!(
            strings(parsed.arguments),
            vec!["--args".to_owned(), "--help".to_owned()]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_args_as_option_value_does_not_start_args_mode() {
        let dir = TempDir::new("args-as-option-value");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&["--arg", "x", "--args", file.to_str().unwrap()]);
        assert_eq!(
            strings(parsed.arguments),
            vec!["--arg".to_owned(), "x".to_owned(), "--args".to_owned()]
        );
        assert_eq!(
            strings(parsed.files),
            vec![file.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn test_double_dash_before_args() {
        let parsed = expect_ok(&["--", "--args"]);
        assert_eq!(strings(parsed.arguments), [] as [String; 0]);
        assert_eq!(strings(parsed.files), vec!["--args".to_owned()]);
    }

    #[test]
    fn test_args_consumes_double_dash() {
        let dir = TempDir::new("args-consumes-double-dash");
        let file = dir.write("one.toml", "i=1\n");
        let parsed = expect_ok(&["--args", "--", file.to_str().unwrap()]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--args".to_owned(),
                "--".to_owned(),
                file.to_string_lossy().into_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_args_without_positionals() {
        let parsed = expect_ok(&["--args"]);
        assert_eq!(strings(parsed.arguments), vec!["--args".to_owned()]);
        assert_eq!(parsed.files, [] as [OsString; 0]);
        assert!(!parsed.help_requested);
    }

    #[test]
    fn test_run_tests_without_filename() {
        // The filename is optional: bare --run-tests reads from
        // stdin in jq/jaq, so it must be forwarded without error.
        let parsed = expect_ok(&["--run-tests"]);
        assert_eq!(strings(parsed.arguments), vec!["--run-tests".to_owned()]);
        assert_eq!(parsed.files, [] as [OsString; 0]);
        assert!(!parsed.help_requested);
    }

    #[test]
    fn test_run_tests_after_filter_without_filename() {
        let parsed = expect_ok(&[".i", "--run-tests"]);
        assert_eq!(
            strings(parsed.arguments),
            vec![".i".to_owned(), "--run-tests".to_owned()]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_run_tests_with_filename() {
        let dir = TempDir::new("run-tests-file");
        let file = dir.write("tests.jq", ".i\n");
        let parsed = expect_ok(&["--run-tests", file.to_str().unwrap()]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--run-tests".to_owned(),
                file.to_string_lossy().into_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }

    #[test]
    fn test_run_tests_with_filename_and_filter() {
        let parsed = expect_ok(&["--run-tests", "tests.jq", ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec![
                "--run-tests".to_owned(),
                "tests.jq".to_owned(),
                ".i".to_owned()
            ]
        );
        assert_eq!(parsed.files, [] as [OsString; 0]);
    }
}
