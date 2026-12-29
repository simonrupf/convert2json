#![warn(clippy::pedantic)]
#![allow(clippy::module_name_repetitions)]
pub mod csv;
pub mod jq;
pub mod json;
pub mod seek;
pub mod toml;
pub mod xml;
pub mod yaml;

extern crate serde_json;
use std::fs::File;
use std::io::{BufRead, BufReader, IsTerminal, StdinLock, stdin};
use std::path::Path;
use std::process::exit;

const HELP_ARGS: [&str; 4] = ["-h", "-?", "--help", "-help"];

// Error exit codes, starting at 1
#[repr(u8)]
pub enum Error {
    InputParsing = 1,
    InputReading,
    FileOpening,
    FileReading,
    JqCalling,
    JqPiping,
    JqWaiting,
    OutputSerialization,
    ArgumentParsing,
    JaqCalling,
    JaqPiping,
    JaqWaiting,
}

/// An argument parsing failure carrying the exit code to exit with and
/// the message to print to standard error. Help is represented as an
/// `ArgError` with exit code 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgError {
    pub exit_code: i32,
    pub message: String,
}

/// Opens a regular file for reading, following symlinks. The file
/// type is checked before opening, so directories, devices and
/// FIFOs are rejected without blocking.
///
/// # Errors
///
/// Returns an [`ArgError`] with [`Error::FileOpening`] when the
/// path is a directory, is not a regular file, or cannot be opened.
pub fn open_reader(path: &Path) -> Result<Box<dyn BufRead>, ArgError> {
    match path.metadata() {
        Ok(metadata) if metadata.is_dir() => {
            return Err(ArgError {
                exit_code: Error::FileOpening as i32,
                message: format!("Error opening file {}: is a directory", path.display()),
            });
        }
        Ok(metadata) if !metadata.is_file() => {
            return Err(ArgError {
                exit_code: Error::FileOpening as i32,
                message: format!("Error opening file {}: not a regular file", path.display()),
            });
        }
        _ => {}
    }
    let file = File::open(path).map_err(|e| ArgError {
        exit_code: Error::FileOpening as i32,
        message: format!("Error opening file {}: {e}", path.display()),
    })?;
    Ok(Box::new(BufReader::new(file)))
}

pub fn stdin_reader() -> StdinLock<'static> {
    let stdin = stdin();
    if stdin.is_terminal() {
        eprintln!("Error reading input: Did you forget to pipe something into us?");
        exit(Error::InputReading as i32);
    }
    stdin.lock()
}

pub fn to_value<E>(input: Result<serde_json::Value, E>) -> serde_json::Value
where
    E: ToString,
{
    match input {
        Ok(data) => data,
        Err(e) => {
            // these give more detailed information using to_string() over std::fmt::display
            eprintln!("Error parsing input: {}", e.to_string());
            exit(Error::InputParsing as i32);
        }
    }
}

// Tests for the shared `open_reader` helper:
//
// ```rust
// pub fn open_reader(path: &Path) -> Result<Box<dyn BufRead>, ArgError>
// ```
//
// It opens a regular file, checking the file type before opening
// (so FIFOs and devices are rejected without blocking), and
// reports directories and other non-regular files as file opening
// errors.
#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::fs;
    use std::io::Read;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = env::temp_dir().join(format!(
                "convert2json-lib-tests-{}-{name}",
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

    fn expect_err(path: &std::path::Path) -> ArgError {
        match super::open_reader(path) {
            Err(err) => err,
            Ok(_) => panic!("expected an ArgError for {}", path.display()),
        }
    }

    #[test]
    fn test_regular_file() {
        let dir = TempDir::new("regular-file");
        let file = dir.write("one.toml", "i=1\n");
        let mut reader = super::open_reader(&file).unwrap();
        let mut contents = String::new();
        reader.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "i=1\n");
    }

    #[test]
    fn test_missing_file() {
        let dir = TempDir::new("missing-file");
        let missing = dir.path().join("missing.toml");
        let err = expect_err(&missing);
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert_eq!(
            err.message,
            format!(
                "Error opening file {}: {}",
                missing.display(),
                std::fs::File::open(&missing).unwrap_err()
            )
        );
    }

    #[test]
    fn test_directory() {
        let dir = TempDir::new("directory");
        let subdir = dir.path().join("subdir");
        fs::create_dir(&subdir).unwrap();
        let err = expect_err(&subdir);
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert_eq!(
            err.message,
            format!("Error opening file {}: is a directory", subdir.display())
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_device_is_not_a_regular_file() {
        let err = expect_err(std::path::Path::new("/dev/null"));
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert_eq!(
            err.message,
            "Error opening file /dev/null: not a regular file"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_fifo_is_not_a_regular_file() {
        let dir = TempDir::new("fifo");
        let fifo = dir.path().join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success(), "mkfifo failed: {status}");
        // Must return immediately, not block opening the FIFO.
        let err = expect_err(&fifo);
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert_eq!(
            err.message,
            format!("Error opening file {}: not a regular file", fifo.display())
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_symlink_to_regular_file() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("symlink");
        let file = dir.write("one.toml", "i=1\n");
        let link = dir.path().join("link.toml");
        symlink(&file, &link).unwrap();
        let mut reader = super::open_reader(&link).unwrap();
        let mut contents = String::new();
        reader.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "i=1\n");
    }

    #[cfg(unix)]
    #[test]
    fn test_dangling_symlink() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("dangling-symlink");
        let link = dir.path().join("link.toml");
        symlink(dir.path().join("missing.toml"), &link).unwrap();
        let err = expect_err(&link);
        assert_eq!(err.exit_code, Error::FileOpening as i32);
        assert_eq!(
            err.message,
            format!(
                "Error opening file {}: {}",
                link.display(),
                std::fs::File::open(&link).unwrap_err()
            )
        );
    }
}
