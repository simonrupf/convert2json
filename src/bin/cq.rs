#![cfg(feature = "cq")]
use convert2json::csv::CsvReader;
use convert2json::jq::Jq;
use std::mem::take;

fn main() {
    let mut csv = CsvReader::new(false);
    let mut jq = Jq::from_args(take(&mut csv.remaining));
    jq.readers().for_each(|reader| csv.append(reader));
    jq.write(csv.results);
}
