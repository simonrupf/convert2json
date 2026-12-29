#![cfg(feature = "csv2json")]
use convert2json::csv::CsvReader;
use convert2json::json::{readers_from, stdout_writer};
use std::mem::take;

fn main() {
    let mut csv = CsvReader::new(true);
    readers_from(take(&mut csv.remaining)).for_each(|reader| csv.append(reader));
    stdout_writer(&csv.results);
}
