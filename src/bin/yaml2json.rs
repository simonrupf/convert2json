#![cfg(feature = "yaml2json")]
use convert2json::json::{readers_from, stdout_writer};
use convert2json::yaml::{document_iterator, options};

fn main() {
    let (options, remaining) = options(true);
    document_iterator(readers_from(remaining), &options, stdout_writer);
}
