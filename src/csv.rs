#![cfg(any(feature = "csv", feature = "csv2json", feature = "cq"))]
extern crate csv;

use super::{Error, exit};
use csv::{ReaderBuilder, Trim};
use pico_args::{Arguments, Error as picoError};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Read;

const HELP: &str = "\
Usage: csv2json [-d <delimiter>] [-q <quote>] [-E <escape>] [--no-trim] [files...]

Reads CSV from files or standard input and converts this to JSON, emitted on standard output. Any errors are reported to standard error and result in a non-zero exit code.

Options:
  -d, --delimiter   field delimiter to use when parsing CSV, defaults to: ,
                    (comma)
  -q, --quote       quote character to use when parsing CSV, defaults to: \"
                    (double quote)
  -E, --escape      escape character to use when parsing CSV, to escape quote
                    characters within a field. By default, quotes get escaped by
                    doubling them.
  --no-trim         do not trim headers & fields. By default, both get trimmed
                    of starting or trailing whitespace characters.
  -h, --help        display usage information
";

pub type CsvMap = HashMap<String, serde_json::Value>;

struct CsvParameters {
    delimiter: Option<u8>,
    quote: Option<u8>,
    escape: Option<u8>,
    no_trim: bool,
}

pub struct CsvReader {
    read: ReaderBuilder,
    pub results: Vec<CsvMap>,
}

impl CsvReader {
    #[must_use]
    pub fn new(exit_on_help: bool) -> Self {
        let arguments = match Self::args(exit_on_help) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("Error {e}");
                exit(Error::ArgumentParsing as i32);
            }
        };
        let mut read = ReaderBuilder::new();
        read.flexible(true);
        if let Some(delimiter) = arguments.delimiter {
            read.delimiter(delimiter);
        }
        if let Some(quote) = arguments.quote {
            read.quote(quote);
        }
        if arguments.escape.is_some() {
            // note that setting this to None would disable escape sequences entirely
            read.escape(arguments.escape).double_quote(false);
        }
        if !arguments.no_trim {
            read.trim(Trim::All);
        }
        Self {
            read,
            results: vec![],
        }
    }

    pub fn append<R: Read>(&mut self, reader: R) {
        for row in self.read.from_reader(reader).deserialize() {
            let record: CsvMap = match row {
                Ok(values) => values,
                Err(e) => {
                    eprintln!("Error parsing input: {e}");
                    exit(Error::InputParsing as i32);
                }
            };
            self.results.push(record);
        }
    }

    fn args(exit_on_help: bool) -> Result<CsvParameters, picoError> {
        let mut pargs = Arguments::from_env();
        let args = CsvParameters {
            delimiter: pargs.opt_value_from_fn(["-d", "--delimiter"], Self::arg_u8)?,
            quote: pargs.opt_value_from_fn(["-q", "--quote"], Self::arg_u8)?,
            escape: pargs.opt_value_from_fn(["-E", "--escape"], Self::arg_u8)?,
            no_trim: pargs.contains("--no-trim"),
        };
        // pico-args doesn't support -help:
        // > short keys should be a single character or a repeated character
        if pargs.contains(["-h", "--help"])
            || pargs.contains("-?")
            || pargs.finish().contains(&OsString::from("-help"))
        {
            eprintln!("{HELP}");
            if exit_on_help {
                exit(0);
            }
        }
        Ok(args)
    }

    fn arg_u8(s: &str) -> Result<u8, &'static str> {
        if s.len() != 1 {
            return Err("argument requires a single character");
        }
        match s.chars().next() {
            Some(c) => Ok(c as u8),
            None => Err("argument is missing a character"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_from(arguments: &[&str]) -> Result<(CsvParameters, Vec<OsString>), picoError> {
        CsvReader::args(
            Arguments::from_vec(arguments.iter().map(OsString::from).collect()),
            false,
        )
    }

    fn remaining(arguments: &[&str]) -> Vec<String> {
        args_from(arguments)
            .unwrap()
            .1
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn test_space_short_delimiter() {
        let (params, _) = args_from(&["csv2json", "-d", ";", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(
            remaining(&["csv2json", "-d", ";", "file.csv"]),
            vec!["csv2json".to_owned(), "file.csv".to_owned()]
        );
    }

    #[test]
    fn test_space_long_delimiter() {
        let (params, _) = args_from(&["csv2json", "--delimiter", ";", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(
            remaining(&["csv2json", "--delimiter", ";", "file.csv"]),
            vec!["csv2json".to_owned(), "file.csv".to_owned()]
        );
    }

    #[test]
    fn test_attached_short_delimiter() {
        let (params, _) = args_from(&["csv2json", "-d;", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(
            remaining(&["csv2json", "-d;", "file.csv"]),
            vec!["csv2json".to_owned(), "file.csv".to_owned()]
        );
    }

    // pico-args is built without the `eq-separator` feature, so the
    // `--delimiter=value` form is not consumed and stays in the
    // remaining arguments for `parse_args_from` to reject as an
    // unknown argument, like for the other tools.
    #[test]
    fn test_long_equals_form_remains() {
        let (params, _) = args_from(&["csv2json", "--delimiter=;", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, None);
        assert_eq!(
            remaining(&["csv2json", "--delimiter=;", "file.csv"]),
            vec![
                "csv2json".to_owned(),
                "--delimiter=;".to_owned(),
                "file.csv".to_owned()
            ]
        );
    }

    #[test]
    fn test_quote_and_escape() {
        let (params, _) = args_from(&["csv2json", "-q", "\"", "-E", "\\", "file.csv"]).unwrap();
        assert_eq!(params.quote, Some(b'"'));
        assert_eq!(params.escape, Some(b'\\'));
        assert_eq!(
            remaining(&["csv2json", "-q", "\"", "-E", "\\", "file.csv"]),
            vec!["csv2json".to_owned(), "file.csv".to_owned()]
        );
    }

    #[test]
    fn test_no_trim() {
        let (params, _) = args_from(&["csv2json", "--no-trim", "file.csv"]).unwrap();
        assert!(params.no_trim);
        assert_eq!(
            remaining(&["csv2json", "--no-trim", "file.csv"]),
            vec!["csv2json".to_owned(), "file.csv".to_owned()]
        );
    }

    #[test]
    fn test_files_preserved_in_order() {
        let (params, _) = args_from(&["csv2json", "a.csv", "-d", ";", "b.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(
            remaining(&["csv2json", "a.csv", "-d", ";", "b.csv"]),
            vec![
                "csv2json".to_owned(),
                "a.csv".to_owned(),
                "b.csv".to_owned()
            ]
        );
    }

    #[test]
    fn test_unknown_option_remains() {
        let (params, _) = args_from(&["csv2json", "--bogus", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, None);
        assert_eq!(
            remaining(&["csv2json", "--bogus", "file.csv"]),
            vec![
                "csv2json".to_owned(),
                "--bogus".to_owned(),
                "file.csv".to_owned()
            ]
        );
    }

    #[test]
    fn test_missing_value() {
        assert!(args_from(&["csv2json", "-d"]).is_err());
    }

    #[test]
    fn test_multi_character_delimiter() {
        assert!(args_from(&["csv2json", "-d", ";;", "file.csv"]).is_err());
    }

    #[test]
    fn test_help_flags_do_not_error() {
        for flag in ["-h", "-?", "--help", "-help"] {
            assert!(
                args_from(&["csv2json", flag, "file.csv"]).is_ok(),
                "flag {flag}"
            );
        }
    }

    #[test]
    fn test_no_arguments() {
        let (params, _) = args_from(&["csv2json"]).unwrap();
        assert_eq!(params.delimiter, None);
        assert_eq!(params.quote, None);
        assert_eq!(params.escape, None);
        assert!(!params.no_trim);
        assert_eq!(remaining(&["csv2json"]), vec!["csv2json".to_owned()]);
    }
}
