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
use super::{Error, HELP_ARGS, exit, stdin_reader};
use serde::Serialize;
use std::env::args;
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind::NotFound};
use std::path::Path;
use std::process::{Child, Command, Stdio};

pub struct Jq {
    child: Child,
    program: String,
    files: Vec<String>,
    help_requested: bool,
}

impl Jq {
    fn is_jq(&mut self) -> bool {
        self.program == "jq"
    }

    pub fn write<T>(&mut self, input: T)
    where
        T: Sized + Serialize,
    {
        if let Some(stdin) = self.child.stdin.as_mut() {
            if let Err(e) = &serde_json::to_writer(stdin, &input) {
                eprintln!("Error serializing output: {e}");
                self.wait();
                exit(Error::OutputSerialization as i32);
            }
        } else {
            eprintln!("Error opening {}'s STDIN for writing", self.program);
            self.wait();
            exit(if self.is_jq() {
                Error::JqPiping
            } else {
                Error::JaqPiping
            } as i32);
        }
    }

    fn wait(&mut self) {
        if let Err(e) = self.child.wait() {
            eprintln!("Error waiting on {}: {e}", self.program);
            exit(if self.is_jq() {
                Error::JqWaiting
            } else {
                Error::JaqWaiting
            } as i32);
        }
    }

    fn parse_args() -> (Vec<String>, Vec<String>, bool) {
        #[derive(PartialEq)]
        enum ArgType {
            Converter,
            Jq,
        }
        let mut arguments: Vec<String> = vec![];
        let mut files: Vec<String> = vec![];
        let mut args_done = false;
        let mut help_requested = false;
        let mut skip: u8 = 0;
        let skip_args = [
            ("--no-trim", 0, ArgType::Converter),
            ("-d", 1, ArgType::Converter),
            ("--delimiter", 1, ArgType::Converter),
            ("-q", 1, ArgType::Converter),
            ("--quote", 1, ArgType::Converter),
            ("-E", 1, ArgType::Converter),
            ("--escape", 1, ArgType::Converter),
            ("--max-depth", 1, ArgType::Converter),
            ("--max-nodes", 1, ArgType::Converter),
            ("--max-events", 1, ArgType::Converter),
            ("--max-scalar-bytes", 1, ArgType::Converter),
            ("--no-limits", 0, ArgType::Converter),
            ("-f", 1, ArgType::Jq),
            ("--from-file", 1, ArgType::Jq),
            ("--run-tests", 1, ArgType::Jq),
            ("--slurpfile", 2, ArgType::Jq),
            ("--rawfile", 2, ArgType::Jq),
        ];
        let mut skip_and_push = false;
        for arg in args().skip(1) {
            if skip > 0 {
                skip -= 1;
                if !skip_and_push {
                    continue;
                }
            } else if let Some((_, args_to_skip, arg_type)) =
                skip_args.iter().find(|&item| item.0 == arg.as_str())
            {
                skip = *args_to_skip;
                skip_and_push = *arg_type == ArgType::Jq;
                if !skip_and_push {
                    continue;
                }
            } else if args_done || Path::new(&arg).is_file() {
                files.push(arg);
                continue;
            } else if arg == "--" {
                args_done = true;
                continue;
            } else if HELP_ARGS.contains(&arg.as_str()) {
                help_requested = true;
            }
            arguments.push(arg);
            if skip_and_push && skip == 0 {
                skip_and_push = false;
            }
        }
        (arguments, files, help_requested)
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
                let file = match File::open(file_name) {
                    Ok(file) => file,
                    Err(e) => {
                        eprintln!("Error opening file {file_name}: {e}");
                        exit(Error::FileOpening as i32);
                    }
                };
                file_readers.push(Box::new(BufReader::new(file)));
            }
        }
        file_readers.into_iter()
    }
}

impl Default for Jq {
    fn default() -> Self {
        let (arguments, files, help_requested) = Self::parse_args();
        let mut program = "jaq".to_string();
        let child = match Command::new(&program)
            .args(&arguments)
            .stdin(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                if NotFound == e.kind() {
                    program = "jq".to_string();
                    match Command::new(&program)
                        .args(&arguments)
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
            files,
            help_requested,
        }
    }
}

impl Drop for Jq {
    fn drop(&mut self) {
        self.wait();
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
        super::parse_args_from(arguments.iter().map(OsString::from))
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

        fn path(&self) -> &std::path::Path {
            &self.0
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
        assert!(parsed.files.is_empty());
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
        assert!(parsed.files.is_empty());
    }

    #[test]
    fn test_missing_file_alone_is_forwarded() {
        let parsed = expect_ok(&["missing"]);
        assert_eq!(strings(parsed.arguments), vec!["missing".to_owned()]);
        assert!(parsed.files.is_empty());
    }

    #[test]
    fn test_help_flags() {
        for flag in HELP_ARGS {
            let parsed = expect_ok(&[flag]);
            assert!(parsed.help_requested, "flag {flag}");
            assert_eq!(strings(parsed.arguments), vec![flag.to_owned()]);
            assert!(parsed.files.is_empty());
        }
    }

    #[test]
    fn test_flags_forwarded() {
        let parsed = expect_ok(&["-n", "-c", ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec!["-n".to_owned(), "-c".to_owned(), ".i".to_owned()]
        );
        assert!(parsed.files.is_empty());
    }

    #[test]
    fn test_option_with_value_forwarded() {
        let parsed = expect_ok(&["--indent", "2", ".i"]);
        assert_eq!(
            strings(parsed.arguments),
            vec!["--indent".to_owned(), "2".to_owned(), ".i".to_owned()]
        );
        assert!(parsed.files.is_empty());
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
        assert!(parsed.files.is_empty());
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
        assert!(parsed.files.is_empty());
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
        assert!(parsed.files.is_empty());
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
        assert!(parsed.files.is_empty());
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
        let parsed = super::parse_args_from([arg.clone()]).unwrap();
        assert_eq!(parsed.arguments, vec![arg]);
        assert!(parsed.files.is_empty());
        assert!(!parsed.help_requested);
    }
}
