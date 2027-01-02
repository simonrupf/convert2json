#![cfg(any(feature = "yaml", feature = "yaml2json", feature = "yq"))]
use super::{Error, exit};
use pico_args::{Arguments, Error as picoError};
use serde::de::{Deserialize, Deserializer, Error as DeError, MapAccess, SeqAccess, Visitor};
use serde_json as j;
use serde_saphyr as y;
use std::ffi::OsString;
use std::fmt;
use std::io::BufRead;

/// Default node cap, kept at the value documented since 3.0.0 even though
/// serde-saphyr 3.2.0 raised its upstream default to 1,000,000.
const MAX_NODES: usize = 250_000;

/// Parses the YAML related command line arguments into parser options.
///
/// Prints the usage information to standard error, if requested, and exits
/// afterwards if `exit_on_help` is set.
#[must_use]
pub fn options(exit_on_help: bool) -> (y::Options, Vec<OsString>) {
    match parse_options(Arguments::from_env(), exit_on_help) {
        Ok(options) => options,
        Err(e) => {
            eprintln!("Error {e}");
            exit(Error::ArgumentParsing as i32);
        }
    }
}

pub fn document_iterator<F>(
    readers: impl Iterator<Item = Box<dyn BufRead>>,
    options: &y::Options,
    mut function: F,
) where
    F: FnMut(j::Value),
{
    for mut reader in readers {
        for document in y::read_with_options::<_, Node>(&mut reader, options.clone()) {
            match document {
                Ok(Node(value)) => function(value),
                Err(e) => {
                    eprintln!("Error parsing input: {e}");
                    if e.budget_breach().is_some() {
                        eprintln!("Hint: the resource limits can be adjusted, see --help");
                    }
                    exit(Error::InputParsing as i32);
                }
            }
        }
    }
}

fn parse_options(
    mut pargs: Arguments,
    exit_on_help: bool,
) -> Result<(y::Options, Vec<OsString>), picoError> {
    let defaults = y::Budget::default();
    let budget = y::budget! {
        // documents get streamed, the remaining limits apply per document
        max_reader_input_bytes: None,
        max_depth: pargs
            .opt_value_from_str("--max-depth")?
            .unwrap_or(defaults.max_depth),
        max_nodes: pargs
            .opt_value_from_str("--max-nodes")?
            .unwrap_or(MAX_NODES),
        max_events: pargs
            .opt_value_from_str("--max-events")?
            .unwrap_or(defaults.max_events),
        max_total_scalar_bytes: pargs
            .opt_value_from_str("--max-scalar-bytes")?
            .unwrap_or(defaults.max_total_scalar_bytes),
    };
    let no_limits = pargs.contains("--no-limits");
    // Check for help flags on a clone: contains() consumes the
    // flags, and callers such as yq need them in the remaining
    // arguments to forward to jq.
    let help_flag = {
        let mut check = pargs.clone();
        check.contains(["-h", "--help"]) || check.contains("-?")
    };
    let remaining = pargs.finish();
    // pico-args doesn't support -help:
    // > short keys should be a single character or a repeated character
    if help_flag || remaining.contains(&OsString::from("-help")) {
        print_help(&defaults);
        if exit_on_help {
            exit(0);
        }
    }
    Ok((
        y::options! {
            budget: if no_limits { None } else { budget },
            // documents are streamed, so structural limits reset per document
            budget_scope: y::budget::EnforcingPolicy::PerDocument,
            // empty and null documents are skipped, as documented since 3.0.0
            skip_null_documents: true,
            // only true & false are booleans, not yes, no, on, off, etc. (Norway problem)
            strict_booleans: true,
            // keep !!binary values base64 encoded, as they may not be valid UTF-8
            ignore_binary_tag_for_string: true,
            // JSON can't represent these, so .nan, .inf & -.inf are kept as strings
            non_finite_float_policy: y::NonFiniteFloatPolicy::AsString,
        },
        remaining,
    ))
}

fn print_help(defaults: &y::Budget) {
    eprintln!(
        "\
Usage: yaml2json [--max-depth <n>] [--max-nodes <n>] [--max-events <n>] [--max-scalar-bytes <n>] [--no-limits] [files...]

Reads YAML from files or standard input and converts this to JSON, emitted on standard output. Any errors are reported to standard error and result in a non-zero exit code.

Options:
  --max-depth         maximum nesting depth of a document, defaults to: {}
  --max-nodes         maximum number of nodes (scalars, sequences & mappings) in
                      a document, defaults to: {}
  --max-events        maximum number of parser events in a document, defaults
                      to: {}
  --max-scalar-bytes  maximum combined size of all scalars in a document, in
                      bytes, defaults to: {}
  --no-limits         disable the above limits, alias expansion remains limited
                      to protect against \"billion laughs\" attacks
  -h, --help          display usage information
",
        defaults.max_depth,
        MAX_NODES,
        defaults.max_events,
        defaults.max_total_scalar_bytes,
    );
}

/// A YAML node, converted into a JSON value.
///
/// Values with a local tag, like `!Foo bar`, get wrapped in an object, using
/// the tag name as key: `{"Foo":"bar"}`. Tags that resolve to a URI, like the
/// YAML core schema ones (`!!str`, `!!float`, etc.), as well as the
/// non-specific tag `!`, only affect how the value gets parsed.
struct Node(j::Value);

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let y::Tagged(Untagged(value), tag) = y::Tagged::<Untagged>::deserialize(deserializer)?;
        let value = match tag.as_deref().and_then(|tag| tag.strip_prefix('!')) {
            Some(name) if !name.is_empty() => {
                j::Value::Object([(name.to_owned(), value)].into_iter().collect())
            }
            _ => value,
        };
        Ok(Self(value))
    }
}

/// The value of a YAML node, without its tag. Its children are tagged nodes.
struct Untagged(j::Value);

impl<'de> Deserialize<'de> for Untagged {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UntaggedVisitor).map(Self)
    }
}

struct UntaggedVisitor;

impl<'de> Visitor<'de> for UntaggedVisitor {
    type Value = j::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any YAML value")
    }

    fn visit_bool<E: DeError>(self, value: bool) -> Result<Self::Value, E> {
        Ok(j::Value::Bool(value))
    }

    fn visit_i64<E: DeError>(self, value: i64) -> Result<Self::Value, E> {
        Ok(j::Value::from(value))
    }

    fn visit_u64<E: DeError>(self, value: u64) -> Result<Self::Value, E> {
        Ok(j::Value::from(value))
    }

    // The f64 casts below lose precision for values beyond the 64-bit range,
    // like earlier serde-saphyr versions and serde_json's own JSON parsing.
    #[allow(clippy::cast_precision_loss)]
    fn visit_i128<E: DeError>(self, value: i128) -> Result<Self::Value, E> {
        // serde-saphyr 3.x reports integers beyond the 64-bit range through the
        // 128-bit visitor methods, whose serde defaults fail.
        self.visit_f64(value as f64)
    }

    #[allow(clippy::cast_precision_loss)]
    fn visit_u128<E: DeError>(self, value: u128) -> Result<Self::Value, E> {
        self.visit_f64(value as f64)
    }

    fn visit_f64<E: DeError>(self, value: f64) -> Result<Self::Value, E> {
        // non-finite floats get passed as strings, see parse_options()
        Ok(j::Number::from_f64(value).map_or(j::Value::Null, j::Value::Number))
    }

    fn visit_str<E: DeError>(self, value: &str) -> Result<Self::Value, E> {
        Ok(j::Value::String(value.to_owned()))
    }

    fn visit_string<E: DeError>(self, value: String) -> Result<Self::Value, E> {
        Ok(j::Value::String(value))
    }

    fn visit_none<E: DeError>(self) -> Result<Self::Value, E> {
        Ok(j::Value::Null)
    }

    fn visit_unit<E: DeError>(self) -> Result<Self::Value, E> {
        Ok(j::Value::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        Node::deserialize(deserializer).map(|Node(value)| value)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(Node(value)) = seq.next_element()? {
            values.push(value);
        }
        Ok(j::Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut object = j::Map::new();
        while let Some((Node(key), Node(value))) = map.next_entry()? {
            object.insert(json_key(key), value);
        }
        Ok(j::Value::Object(object))
    }
}

/// Convert a YAML mapping key into a JSON object key.
/// JSON only allows strings as keys, but YAML mappings can have arbitrary
/// values as keys. These get serialized as JSON strings.
fn json_key(key: j::Value) -> String {
    match key {
        j::Value::String(string) => string,
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options_from(arguments: &[&str]) -> y::Options {
        parse_options(
            Arguments::from_vec(arguments.iter().map(OsString::from).collect()),
            false,
        )
        .unwrap()
        .0
    }

    fn parse(arguments: &[&str]) -> Result<(y::Options, Vec<OsString>), picoError> {
        parse_options(
            Arguments::from_vec(arguments.iter().map(OsString::from).collect()),
            false,
        )
    }

    fn remaining(arguments: &[&str]) -> Vec<String> {
        parse(arguments)
            .unwrap()
            .1
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn convert(input: &str, arguments: &[&str]) -> Result<Vec<j::Value>, y::Error> {
        y::read_with_options::<_, Node>(&mut input.as_bytes(), options_from(arguments))
            .map(|document| document.map(|Node(value)| value))
            .collect()
    }

    #[test]
    fn test_read() {
        let input = r#"--- # The Smiths
- {name: John Smith, age: 33}
- name: Mary Smith
  age: 27
#- [name, age]: [Rae Smith, 4]
---
receipt:     Oz-Ware Purchase Invoice
date:        2012-08-06
customer:
    first_name:   Dorothy
    family_name:  Gale

items:
    - part_no:   A4786
      descrip:   Water Bucket (Filled)
      price:     1.47
      quantity:  4

    - part_no:   E1628
      descrip:   High Heeled "Ruby" Slippers
      size:      8
      price:     133.7
      quantity:  1

bill-to:  &id001
    street: |
            123 Tornado Alley
            Suite 16
    city:   East Centerville
    state:  KS

ship-to:  *id001

specialDelivery:  >
    Follow the Yellow Brick
    Road to the Emerald City.
    Pay no attention to the
    man behind the curtain.
...
---
singleton_map_style:
  a:
    Int: 2
  bs:
  - Int: 3
  c:
    Foo: bar
  d: 123
  e: 123
  f: False # No & no are interpreted as strings to avoid the Norway problem
---
tagged_style:
  a: !Int 0
  bs:
  - !Int 1
  c: !Foo "bar"
  d: !!float 123  # float, via explicit data type prefixed by (!!)
  e: !!str 123    # string, via explicit type
  f: !!str No     # string, not a boolean (Norway problem)"#;
        let readers: Vec<Box<dyn BufRead>> = vec![Box::new(input.as_bytes())];
        let mut results = vec![];
        document_iterator(readers.into_iter(), &options_from(&[]), |value| {
            results.push(j::to_string(&value));
        });
        assert_eq!(results.len(), 4);

        let result = results.pop().unwrap();
        assert!(result.is_ok());
        assert_eq!(
            result.unwrap(),
            r#"{"tagged_style":{"a":{"Int":0},"bs":[{"Int":1}],"c":{"Foo":"bar"},"d":123.0,"e":"123","f":"No"}}"#
        );

        let result = results.pop().unwrap();
        assert!(result.is_ok());
        assert_eq!(
            result.unwrap(),
            r#"{"singleton_map_style":{"a":{"Int":2},"bs":[{"Int":3}],"c":{"Foo":"bar"},"d":123,"e":123,"f":false}}"#
        );

        let result = results.pop().unwrap();
        assert!(result.is_ok());
        assert_eq!(
            result.unwrap(),
            r#"{"receipt":"Oz-Ware Purchase Invoice","date":"2012-08-06","customer":{"first_name":"Dorothy","family_name":"Gale"},"items":[{"part_no":"A4786","descrip":"Water Bucket (Filled)","price":1.47,"quantity":4},{"part_no":"E1628","descrip":"High Heeled \"Ruby\" Slippers","size":8,"price":133.7,"quantity":1}],"bill-to":{"street":"123 Tornado Alley\nSuite 16\n","city":"East Centerville","state":"KS"},"ship-to":{"street":"123 Tornado Alley\nSuite 16\n","city":"East Centerville","state":"KS"},"specialDelivery":"Follow the Yellow Brick Road to the Emerald City. Pay no attention to the man behind the curtain.\n"}"#
        );

        let result = results.pop().unwrap();
        assert!(result.is_ok());
        assert_eq!(
            result.unwrap(),
            r#"[{"name":"John Smith","age":33},{"name":"Mary Smith","age":27}]"#
        );
    }

    #[test]
    fn test_booleans() {
        assert_eq!(
            convert("[true, True, TRUE, false, False, FALSE]", &[]).unwrap(),
            vec![json!([true, true, true, false, false, false])]
        );
        assert_eq!(
            convert("[yes, no, on, off, y, n]", &[]).unwrap(),
            vec![json!(["yes", "no", "on", "off", "y", "n"])]
        );
    }

    #[test]
    fn test_tags() {
        let input = r"
local_scalar: !Point 1
local_sequence: !Polygon [1, 2]
local_mapping: !Point {x: 1, y: 2}
nested: !Outer [!Inner 1]
non_specific: ! 123
core_string: !!str 1.5
core_float: !!float 1
binary: !!binary aGVsbG8=
global: !<tag:example.com,2026:widget> value
";
        assert_eq!(
            convert(input, &[]).unwrap(),
            vec![json!({
                "local_scalar": {"Point": 1},
                "local_sequence": {"Polygon": [1, 2]},
                "local_mapping": {"Point": {"x": 1, "y": 2}},
                "nested": {"Outer": [{"Inner": 1}]},
                "non_specific": "123",
                "core_string": "1.5",
                "core_float": 1.0,
                "binary": "aGVsbG8=",
                "global": "value",
            })]
        );
    }

    #[test]
    fn test_keys() {
        let input = r"
200: integer
1.5: float
true: boolean
~: null
[a, b]: sequence
!Tag key: tagged
";
        assert_eq!(
            convert(input, &[]).unwrap(),
            vec![json!({
                "200": "integer",
                "1.5": "float",
                "true": "boolean",
                "null": null,
                r#"["a","b"]"#: "sequence",
                r#"{"Tag":"key"}"#: "tagged",
            })]
        );
    }

    #[test]
    fn test_non_finite_floats() {
        assert_eq!(
            convert("[.nan, .NaN, .inf, -.Inf, 1e999]", &[]).unwrap(),
            vec![json!([".nan", ".nan", ".inf", "-.inf", ".inf"])]
        );
    }

    #[test]
    fn test_merge_keys() {
        let input = r"
base: &base {a: 1, b: 2}
derived:
  <<: *base
  c: 3
";
        assert_eq!(
            convert(input, &[]).unwrap(),
            vec![json!({"base": {"a": 1, "b": 2}, "derived": {"a": 1, "b": 2, "c": 3}})]
        );
    }

    #[test]
    fn test_null_documents_skipped() {
        assert_eq!(
            convert("---\n~\n---\nfoo: bar\n---\n", &[]).unwrap(),
            vec![json!({"foo": "bar"})]
        );
    }

    #[test]
    fn test_big_integers() {
        // serde-saphyr 3.x reports integers beyond the 64-bit range through the
        // 128-bit visitor methods; they stay f64 numbers like before.
        assert_eq!(
            convert("[18446744073709551616, -99999999999999999999]", &[]).unwrap(),
            vec![json!([1.844_674_407_370_955_2e19, -1e20])]
        );
        assert_eq!(
            convert("18446744073709551616: v", &[]).unwrap(),
            vec![json!({"1.8446744073709552e+19": "v"})]
        );
        assert_eq!(
            convert("!Big 340282366920938463463374607431768211455", &[]).unwrap(),
            vec![json!({"Big": 3.402_823_669_209_385e38})]
        );
    }

    #[test]
    fn test_limits() {
        let nested = "[[[1, 2, 3]]]";
        assert!(convert(nested, &[]).is_ok());
        for arguments in [
            ["--max-depth", "2"],
            ["--max-nodes", "5"],
            ["--max-events", "5"],
            ["--max-scalar-bytes", "2"],
        ] {
            let error = convert(nested, &arguments).unwrap_err();
            assert!(error.budget_breach().is_some(), "{arguments:?}: {error}");
        }
        assert_eq!(
            convert(nested, &["--max-nodes", "5", "--no-limits"]).unwrap(),
            vec![json!([[[1, 2, 3]]])]
        );
        let arguments = vec!["--max-depth".into(), "deep".into()];
        assert!(parse_options(Arguments::from_vec(arguments), false).is_err());
    }

    #[test]
    fn test_default_options_pin_streaming_behaviour() {
        // serde-saphyr 3.2.0 raised the upstream max_nodes default to
        // 1,000,000; the CLI keeps the 250,000 cap documented since 3.0.0.
        // skip_null_documents and the per-document budget scope are also
        // pinned explicitly instead of relying on upstream defaults.
        let options = options_from(&[]);
        let budget = options.budget.unwrap();
        assert_eq!(budget.max_nodes, 250_000);
        assert_eq!(budget.max_depth, 64);
        assert_eq!(budget.max_events, 1_000_000);
        assert_eq!(budget.max_total_scalar_bytes, 67_108_864);
        assert!(options.skip_null_documents);
        assert_eq!(
            options.budget_scope,
            y::budget::EnforcingPolicy::PerDocument
        );
    }

    #[test]
    fn test_default_max_nodes_enforced() {
        // 250,000 scalars in one sequence are 250,001 nodes.
        let input = format!(
            "[{}]",
            (0..250_000)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let error = convert(&input, &[]).unwrap_err();
        assert!(error.budget_breach().is_some(), "{error}");
        let result = convert(&input, &["--max-nodes", "1000000"]).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].as_array().unwrap().len(), 250_000);
    }

    #[test]
    fn test_budget_resets_per_document() {
        // Each document is below the cap, but together they exceed it, so
        // they only pass if the budget resets for every document.
        let document = format!(
            "[{}]",
            (0..100_000)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let input = format!("{document}\n---\n{document}\n---\n{document}\n");
        let result = convert(&input, &[]).unwrap();
        assert_eq!(result.len(), 3);
        assert!(
            result
                .iter()
                .all(|value| value.as_array().unwrap().len() == 100_000)
        );
    }

    #[test]
    fn test_budget_error_messages_report_count_and_limit() {
        let nested = "[[[1, 2, 3]]]";
        let error = convert(nested, &["--max-nodes", "5"]).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("YAML node count 6 exceeds Budget::max_nodes (5)"),
            "{error}"
        );
        let error = convert(nested, &["--max-events", "5"]).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("YAML event count 6 exceeds Budget::max_events (5)"),
            "{error}"
        );
    }

    #[test]
    fn test_empty_and_comment_only_inputs_produce_no_output() {
        // Unlike single-document APIs, the reader iterator used here
        // yields nothing for empty or comment-only input.
        for input in [
            "",
            "# only a comment\n",
            "---\n",
            "---\n---\n",
            "~\n",
            "null\n",
        ] {
            assert_eq!(
                convert(input, &[]).unwrap(),
                Vec::<j::Value>::new(),
                "{input:?}"
            );
        }
        assert_eq!(
            convert("---\n---\nfoo: bar\n", &[]).unwrap(),
            vec![json!({"foo": "bar"})]
        );
    }

    #[test]
    fn test_quoted_scalars_stay_strings() {
        // coerce_quoted_scalars only affects directly typed fields; this
        // generic deserialize_any conversion keeps quoted and block
        // scalars as strings.
        let input = "port: \"8080\"\nenabled: \"true\"\npi: '3.14'\nblock: |\n  8080\n";
        assert_eq!(
            convert(input, &[]).unwrap(),
            vec![json!({
                "port": "8080",
                "enabled": "true",
                "pi": "3.14",
                "block": "8080\n",
            })]
        );
    }

    #[test]
    fn test_error_line_with_crlf_and_lone_cr() {
        for input in ["a: 1\r\nb: [unclosed\r\n", "a: 1\rb: [unclosed\r"] {
            let error = convert(input, &[]).unwrap_err();
            assert!(
                error.to_string().contains("line 2, column 4"),
                "{input:?}: {error}"
            );
        }
    }

    #[test]
    fn test_anchored_tagged_values() {
        assert_eq!(
            convert("x: &a !V 42\ny: *a\n", &[]).unwrap(),
            vec![json!({"x": {"V": 42}, "y": {"V": 42}})]
        );
        assert_eq!(
            convert("x: &a {V: &b 42}\n", &[]).unwrap(),
            vec![json!({"x": {"V": 42}})]
        );
    }

    #[test]
    fn test_iterator_resumes_after_alias_error() {
        // The iterator itself recovers at the next document boundary.
        // document_iterator deliberately exits on the first error instead,
        // so a recovered fragment is never emitted.
        let input = "*nope\n---\nfoo: bar\n";
        let mut bytes = input.as_bytes();
        let mut documents = y::read_with_options::<_, Node>(&mut bytes, options_from(&[]));
        assert!(documents.next().unwrap().is_err());
        let Node(value) = documents.next().unwrap().unwrap();
        assert_eq!(value, json!({"foo": "bar"}));
    }

    #[test]
    fn test_space_option_remaining() {
        assert_eq!(
            remaining(&["--max-depth", "5", "file.yaml"]),
            vec!["file.yaml".to_owned()]
        );
    }

    #[test]
    fn test_no_limits_remaining() {
        assert_eq!(
            remaining(&["--no-limits", "file.yaml"]),
            vec!["file.yaml".to_owned()]
        );
    }

    #[test]
    fn test_multiple_options_and_files_order() {
        assert_eq!(
            remaining(&["--no-limits", "--max-nodes", "10", "a.yaml", "b.yaml"]),
            vec!["a.yaml".to_owned(), "b.yaml".to_owned()]
        );
    }

    // pico-args is built without the `eq-separator` feature, so the
    // `--max-depth=value` form is not consumed and stays in the
    // remaining arguments for `parse_args_from` to reject as an
    // unknown argument, like for the other tools.
    #[test]
    fn test_long_equals_form_remains() {
        assert_eq!(
            remaining(&["--max-depth=5", "file.yaml"]),
            vec!["--max-depth=5".to_owned(), "file.yaml".to_owned()]
        );
    }

    #[test]
    fn test_unknown_option_remains() {
        assert_eq!(
            remaining(&["--bogus", "file.yaml"]),
            vec!["--bogus".to_owned(), "file.yaml".to_owned()]
        );
    }

    #[test]
    fn test_missing_value() {
        assert!(parse(&["--max-depth"]).is_err());
    }

    #[test]
    fn test_help_flags_do_not_error() {
        for flag in ["-h", "-?", "--help", "-help"] {
            assert!(parse(&[flag, "file.yaml"]).is_ok(), "flag {flag}");
        }
    }

    #[test]
    fn test_no_arguments_remaining() {
        assert_eq!(remaining(&[]), Vec::<String>::new());
    }
}
