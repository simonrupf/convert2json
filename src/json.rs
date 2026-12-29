#![cfg(any(
    feature = "bson2json",
    feature = "cbor2json",
    feature = "csv2json",
    feature = "ini2json",
    feature = "msg2json",
    feature = "plist2json",
    feature = "toml2json",
    feature = "xml2json",
    feature = "yaml2json"
))]
use super::{Error, HELP_ARGS, exit, stdin_reader};
use serde::Serialize;
use std::env::args;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead, BufReader, stdout};
use std::path::Path;

pub fn parse_args() -> impl Iterator<Item = Box<dyn BufRead>> {
    let mut file_readers: Vec<Box<dyn BufRead>> = vec![];
    let mut arguments = args();
    if arguments.len() > 1 {
        let tool_path = arguments.next().unwrap_or_default();
        for arg in arguments {
            if HELP_ARGS.contains(&arg.as_str()) {
                let suffix = "2json";
                let tool = Path::new(&tool_path)
                    .file_name()
                    .unwrap_or_else(|| OsStr::new(suffix))
                    .to_string_lossy();
                let format = tool[..tool.len() - suffix.len()].to_uppercase();
                eprintln!(
                    "Usage: {tool} [-h|--help] [{format} files... | < <{format} input>]\n\nReads {format} from files or standard input and converts this to JSON, emitted on standard output. Any errors are reported to standard error and result in a non-zero exit code."
                );
                exit(0);
            }
            if Path::new(&arg).is_file() {
                let file = match File::open(&arg) {
                    Ok(file) => file,
                    Err(e) => {
                        eprintln!("Error opening file {arg}: {e}");
                        exit(Error::FileOpening as i32);
                    }
                };
                file_readers.push(Box::new(BufReader::new(file)));
            }
        }
    }
    if file_readers.is_empty() {
        file_readers.push(Box::new(stdin_reader()));
    }
    file_readers.into_iter()
}

pub fn stdout_writer<T>(input: T)
where
    T: Sized + Serialize,
{
    if let Err(e) = serde_json::to_writer(stdout(), &input) {
        eprintln!("Error serializing output: {e}");
        exit(Error::OutputSerialization as i32);
    }
}

// Tests for the planned `Result`-returning `parse_args` interface:
//
// ```rust,ignore
// pub fn parse_args<I, S>(args: I) -> Result<Vec<Box<dyn BufRead>>, ArgError>
// where
//     I: IntoIterator<Item = S>,
//     S: AsRef<OsStr>,
// ```
//
// `ArgError` carries the exit code to exit with and the message to print
// to stderr (help is represented as an error with exit code 0). These
// tests do not compile against the current `parse_args` yet; they are
// written first and the implementation follows in a separate commit.
#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::ffi::OsString;
    use std::fs;
    use std::io::Read;
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<Vec<Box<dyn BufRead>>, ArgError> {
        super::parse_args(args.iter().map(OsString::from))
    }

    fn expect_err(result: Result<Vec<Box<dyn BufRead>>, ArgError>) -> ArgError {
        match result {
            Err(err) => err,
            Ok(_) => panic!("expected an ArgError, got readers"),
        }
    }

    fn read_all(readers: Vec<Box<dyn BufRead>>) -> Vec<String> {
        readers
            .into_iter()
            .map(|mut reader| {
                let mut contents = String::new();
                reader.read_to_string(&mut contents).unwrap();
                contents
            })
            .collect()
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = env::temp_dir().join(format!(
                "convert2json-json-tests-{}-{name}",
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

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_single_file() {
        let dir = TempDir::new("single-file");
        let file = dir.write("one.toml", "i=1\n");
        let readers = parse(&["toml2json", file.to_str().unwrap()]).unwrap();
        assert_eq!(read_all(readers), vec!["i=1\n".to_owned()]);
    }

    #[test]
    fn test_multiple_files_preserve_order() {
        let dir = TempDir::new("multiple-files");
        let first = dir.write("first.toml", "first\n");
        let second = dir.write("second.toml", "second\n");
        let readers = parse(&[
            "toml2json",
            first.to_str().unwrap(),
            second.to_str().unwrap(),
        ])
        .unwrap();
        assert_eq!(
            read_all(readers),
            vec!["first\n".to_owned(), "second\n".to_owned()]
        );
    }

    #[test]
    fn test_missing_file() {
        let dir = TempDir::new("missing-file");
        let missing = dir.path().join("missing.toml");
        let err = expect_err(parse(&["toml2json", missing.to_str().unwrap()]));
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert_eq!(
            err.message,
            format!(
                "Error opening file {}: {}",
                missing.display(),
                std::io::Error::from(std::io::ErrorKind::NotFound)
            )
        );
    }

    #[test]
    fn test_directory() {
        let dir = TempDir::new("directory");
        let subdir = dir.path().join("subdir");
        fs::create_dir(&subdir).unwrap();
        let err = expect_err(parse(&["toml2json", subdir.to_str().unwrap()]));
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert_eq!(
            err.message,
            format!("Error opening file {}: is a directory", subdir.display())
        );
    }

    #[test]
    fn test_help_flags() {
        for flag in HELP_ARGS {
            let err = expect_err(parse(&["toml2json", flag]));
            assert_eq!(err.exit_code, 0, "flag {flag}");
            assert!(
                err.message.starts_with("Usage: toml2json "),
                "flag {flag}: unexpected message: {}",
                err.message
            );
            assert!(
                err.message.contains("TOML"),
                "flag {flag}: unexpected message: {}",
                err.message
            );
        }
    }

    #[test]
    fn test_help_with_short_tool_name() {
        let err = expect_err(parse(&["foo", "--help"]));
        assert_eq!(err.exit_code, 0);
        assert!(
            err.message.starts_with("Usage: foo "),
            "unexpected message: {}",
            err.message
        );
        assert!(
            err.message.contains("FOO"),
            "unexpected message: {}",
            err.message
        );
    }

    #[test]
    fn test_help_takes_precedence_over_later_missing_file() {
        let dir = TempDir::new("help-first");
        let missing = dir.path().join("missing.toml");
        let err = expect_err(parse(&["toml2json", "--help", missing.to_str().unwrap()]));
        assert_eq!(err.exit_code, 0);
        assert!(
            err.message.starts_with("Usage: toml2json "),
            "unexpected message: {}",
            err.message
        );
    }

    #[test]
    fn test_missing_file_takes_precedence_over_later_help() {
        let dir = TempDir::new("missing-first");
        let missing = dir.path().join("missing.toml");
        let err = expect_err(parse(&["toml2json", missing.to_str().unwrap(), "--help"]));
        assert_eq!(err.exit_code, Error::FileOpening as i32);
    }

    #[test]
    fn test_unknown_options() {
        for flag in ["--bogus", "-x"] {
            let err = expect_err(parse(&["toml2json", flag]));
            assert_eq!(err.exit_code, Error::ArgumentParsing as i32, "flag {flag}");
            assert_eq!(err.message, format!("Error: unknown argument {flag}"));
        }
    }

    #[test]
    fn test_double_dash_allows_existing_file() {
        let dir = TempDir::new("double-dash-file");
        let file = dir.write("one.toml", "i=1\n");
        let readers = parse(&["toml2json", "--", file.to_str().unwrap()]).unwrap();
        assert_eq!(read_all(readers), vec!["i=1\n".to_owned()]);
    }

    #[test]
    fn test_double_dash_treats_help_flag_as_file() {
        let err = expect_err(parse(&["toml2json", "--", "-h"]));
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert!(
            err.message.starts_with("Error opening file -h: "),
            "unexpected message: {}",
            err.message
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_non_utf8_argument() {
        use std::os::unix::ffi::OsStringExt;
        let arg = OsString::from_vec(vec![0xff]);
        let err = expect_err(super::parse_args([OsString::from("toml2json"), arg]));
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert!(
            err.message.starts_with("Error opening file "),
            "unexpected message: {}",
            err.message
        );
    }
}
