#![cfg(any(feature = "csv", feature = "csv2json", feature = "cq"))]
extern crate csv;

use super::{Error, exit};
use csv::{ReaderBuilder, Trim};
use pico_args::{Arguments, Error as picoError};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;
use std::collections::{HashMap, hash_map::Entry};
use std::ffi::OsString;
use std::fmt;
use std::io::Read;

const HELP: &str = "\
Usage: csv2json [-d <delimiter>] [-q <quote>] [-E <escape>] [--no-trim] [--preserve-duplicates] [files...]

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
  --preserve-duplicates
                    collect values from columns with the same header into an
                    array in column order. By default, the last value wins.
  -h, --help        display usage information
";

pub type CsvMap = HashMap<String, Value>;

struct Row<const PRESERVE_DUPLICATES: bool>(CsvMap);

impl<'de, const PRESERVE_DUPLICATES: bool> Deserialize<'de> for Row<PRESERVE_DUPLICATES> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_map(RowVisitor {
                preserve_duplicates: PRESERVE_DUPLICATES,
            })
            .map(Self)
    }
}

struct RowVisitor {
    preserve_duplicates: bool,
}

impl<'de> Visitor<'de> for RowVisitor {
    type Value = CsvMap;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a CSV row with headers")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut row: M) -> Result<CsvMap, M::Error> {
        let mut record = CsvMap::new();
        while let Some((header, value)) = row.next_entry()? {
            if self.preserve_duplicates {
                match record.entry(header) {
                    Entry::Vacant(entry) => {
                        entry.insert(value);
                    }
                    Entry::Occupied(mut entry) => match entry.get_mut() {
                        Value::Array(values) => values.push(value),
                        first => *first = Value::Array(vec![first.take(), value]),
                    },
                }
            } else {
                // Last value wins for a repeated header.
                record.insert(header, value);
            }
        }
        Ok(record)
    }
}

struct CsvParameters {
    delimiter: Option<u8>,
    quote: Option<u8>,
    escape: Option<u8>,
    no_trim: bool,
    preserve_duplicates: bool,
}

pub struct CsvReader {
    read: ReaderBuilder,
    preserve_duplicates: bool,
    pub results: Vec<CsvMap>,
    /// Arguments left over after parsing the CSV options, such as
    /// the input files, for the caller to handle.
    pub remaining: Vec<OsString>,
}

impl CsvReader {
    #[must_use]
    pub fn new(exit_on_help: bool) -> Self {
        let (arguments, remaining) = match Self::args(Arguments::from_env(), exit_on_help) {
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
            preserve_duplicates: arguments.preserve_duplicates,
            results: vec![],
            remaining,
        }
    }

    pub fn append<R: Read>(&mut self, reader: R) {
        if self.preserve_duplicates {
            self.append_rows::<true>(reader);
        } else {
            self.append_rows::<false>(reader);
        }
    }

    fn append_rows<const PRESERVE_DUPLICATES: bool>(&mut self, reader: impl Read) {
        self.results.extend(
            self.read
                .from_reader(reader)
                .deserialize::<Row<PRESERVE_DUPLICATES>>()
                .map(|row| Self::parse_or_exit(row).0),
        );
    }

    fn parse_or_exit<T>(result: csv::Result<T>) -> T {
        result.unwrap_or_else(|e| {
            eprintln!("Error parsing input: {e}");
            exit(Error::InputParsing as i32);
        })
    }

    fn args(
        mut pargs: Arguments,
        exit_on_help: bool,
    ) -> Result<(CsvParameters, Vec<OsString>), picoError> {
        let args = CsvParameters {
            delimiter: pargs.opt_value_from_fn(["-d", "--delimiter"], Self::arg_u8)?,
            quote: pargs.opt_value_from_fn(["-q", "--quote"], Self::arg_u8)?,
            escape: pargs.opt_value_from_fn(["-E", "--escape"], Self::arg_u8)?,
            no_trim: pargs.contains("--no-trim"),
            preserve_duplicates: pargs.contains("--preserve-duplicates"),
        };
        // Check for help flags on a clone: contains() consumes the
        // flags, and callers such as cq need them in the remaining
        // arguments to forward to jq.
        let help_flag = {
            let mut check = pargs.clone();
            check.contains(["-h", "--help"]) || check.contains("-?")
        };
        let remaining = pargs.finish();
        // pico-args doesn't support -help:
        // > short keys should be a single character or a repeated character
        if help_flag || remaining.contains(&OsString::from("-help")) {
            eprintln!("{HELP}");
            if exit_on_help {
                exit(0);
            }
        }
        Ok((args, remaining))
    }

    fn arg_u8(s: &str) -> Result<u8, &'static str> {
        if s.len() != 1 {
            return Err("argument requires a single byte");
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
        let (params, _) = args_from(&["-d", ";", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(
            remaining(&["-d", ";", "file.csv"]),
            vec!["file.csv".to_owned()]
        );
    }

    #[test]
    fn test_space_long_delimiter() {
        let (params, _) = args_from(&["--delimiter", ";", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(
            remaining(&["--delimiter", ";", "file.csv"]),
            vec!["file.csv".to_owned()]
        );
    }

    #[test]
    fn test_attached_short_delimiter() {
        let (params, _) = args_from(&["-d;", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(remaining(&["-d;", "file.csv"]), vec!["file.csv".to_owned()]);
    }

    // pico-args is built without the `eq-separator` feature, so the
    // `--delimiter=value` form is not consumed and stays in the
    // remaining arguments for `parse_args_from` to reject as an
    // unknown argument, like for the other tools.
    #[test]
    fn test_long_equals_form_remains() {
        let (params, _) = args_from(&["--delimiter=;", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, None);
        assert_eq!(
            remaining(&["--delimiter=;", "file.csv"]),
            vec!["--delimiter=;".to_owned(), "file.csv".to_owned()]
        );
    }

    #[test]
    fn test_quote_and_escape() {
        let (params, _) = args_from(&["-q", "\"", "-E", "\\", "file.csv"]).unwrap();
        assert_eq!(params.quote, Some(b'"'));
        assert_eq!(params.escape, Some(b'\\'));
        assert_eq!(
            remaining(&["-q", "\"", "-E", "\\", "file.csv"]),
            vec!["file.csv".to_owned()]
        );
    }

    #[test]
    fn test_no_trim() {
        let (params, _) = args_from(&["--no-trim", "file.csv"]).unwrap();
        assert!(params.no_trim);
        assert_eq!(
            remaining(&["--no-trim", "file.csv"]),
            vec!["file.csv".to_owned()]
        );
    }

    #[test]
    fn test_files_preserved_in_order() {
        let (params, _) = args_from(&["a.csv", "-d", ";", "b.csv"]).unwrap();
        assert_eq!(params.delimiter, Some(b';'));
        assert_eq!(
            remaining(&["a.csv", "-d", ";", "b.csv"]),
            vec!["a.csv".to_owned(), "b.csv".to_owned()]
        );
    }

    #[test]
    fn test_unknown_option_remains() {
        let (params, _) = args_from(&["--bogus", "file.csv"]).unwrap();
        assert_eq!(params.delimiter, None);
        assert_eq!(
            remaining(&["--bogus", "file.csv"]),
            vec!["--bogus".to_owned(), "file.csv".to_owned()]
        );
    }

    #[test]
    fn test_missing_value() {
        assert!(args_from(&["-d"]).is_err());
    }

    #[test]
    fn test_multi_character_delimiter() {
        assert!(args_from(&["-d", ";;", "file.csv"]).is_err());
    }

    #[test]
    fn test_multi_byte_delimiter() {
        // A single multi-byte character is not a single byte, and
        // the error must say so.
        let Err(err) = args_from(&["-d", "é", "file.csv"]) else {
            panic!("expected an error");
        };
        assert!(
            err.to_string().contains("single byte"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_help_flags_do_not_error() {
        for flag in ["-h", "-?", "--help", "-help"] {
            assert!(args_from(&[flag, "file.csv"]).is_ok(), "flag {flag}");
        }
    }

    #[test]
    fn test_no_arguments() {
        let (params, _) = args_from(&[]).unwrap();
        assert_eq!(params.delimiter, None);
        assert_eq!(params.quote, None);
        assert_eq!(params.escape, None);
        assert!(!params.no_trim);
        assert_eq!(remaining(&[]), Vec::<String>::new());
    }
}
