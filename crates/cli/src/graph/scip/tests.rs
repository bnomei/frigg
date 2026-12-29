//! Tests for the SCIP wire format: encodings other producers use, damaged input, and round trips.

use std::io::Cursor;

use super::reader::{ScipDocumentReader, ScipIndexReader, ScipKindRecord, ScipReadError};
use super::wire::{WireError, WireErrorReason};
use super::*;

type Occurrence = (String, Vec<i64>, i64);
type Symbol = (String, String, i64, Vec<(String, [bool; 4])>);
type Document = (String, Vec<Occurrence>, Vec<Symbol>);

/// Decodes every record of a payload, the way ingest walks it.
fn decode(payload: &[u8]) -> Result<Vec<Document>, WireError> {
    let (_, documents) = ScipIndexReader::new(Cursor::new(payload), payload.len())
        .find_documents(usize::MAX)
        .map_err(|error| match error {
            ScipReadError::Wire(error) => error,
            ScipReadError::Io(error) => unreachable!("bytes in memory should be readable: {error}"),
        })?;
    documents
        .into_iter()
        .map(|part| {
            let document = ScipDocumentReader::new(&payload[part.clone()], part.start);
            let occurrences = document
                .occurrences()
                .map(|record| {
                    let record = record?;
                    let range = record.range.values().unwrap_or_default().to_vec();
                    Ok((record.symbol.into_owned(), range, record.symbol_roles))
                })
                .collect::<Result<_, WireError>>()?;
            let symbols = document
                .symbols()
                .map(|record| {
                    let record = record?;
                    let kind = match record.kind {
                        Some(ScipKindRecord::Number(number)) => number,
                        _ => -1,
                    };
                    let relationships = record
                        .relationships
                        .into_iter()
                        .map(|to| {
                            let flags = [
                                to.is_reference,
                                to.is_implementation,
                                to.is_type_definition,
                                to.is_definition,
                            ];
                            (to.symbol.into_owned(), flags)
                        })
                        .collect();
                    Ok((
                        record.symbol.into_owned(),
                        record.display_name.into_owned(),
                        kind,
                        relationships,
                    ))
                })
                .collect::<Result<_, WireError>>()?;
            let (path, _) = document.path_and_column_unit()?;
            Ok((path.to_owned(), occurrences, symbols))
        })
        .collect()
}

fn sample_index() -> Vec<u8> {
    let metadata = ScipMetadata {
        tool_name: "frigg-test",
        tool_version: "1.0.0",
        project_root: "file:///fixture",
    };
    let mut writer = ScipWriter::new(Vec::new(), &metadata).expect("metadata should serialize");
    writer
        .write_document(&ScipDocument {
            language: "rust",
            relative_path: "src/größe.rs",
            occurrences: &[
                ScipOccurrence {
                    symbol: "test pkg größe().",
                    range: ScipRange::on_line(0, 3, 300),
                    symbol_roles: 1,
                },
                ScipOccurrence {
                    symbol: "test pkg other#",
                    range: ScipRange {
                        start_line: 7,
                        start_column: 200,
                        end_line: 70_000,
                        end_column: 0,
                    },
                    symbol_roles: 0,
                },
            ],
            symbols: &[ScipSymbol {
                symbol: "test pkg größe().",
                display_name: "größe",
                kind: ScipSymbolKind::StaticVariable,
                relationships: &[ScipRelationship {
                    symbol: "test pkg other#",
                    is_implementation: true,
                    is_definition: true,
                    ..ScipRelationship::default()
                }],
            }],
        })
        .expect("document should serialize");
    writer
        .write_document(&ScipDocument {
            language: "rust",
            relative_path: "src/empty.rs",
            occurrences: &[],
            symbols: &[],
        })
        .expect("document should serialize");
    writer.finish().expect("index should serialize")
}

#[test]
fn written_index_reads_back_unchanged() {
    let documents = decode(&sample_index()).expect("written index should decode");

    assert_eq!(
        documents,
        vec![
            (
                "src/größe.rs".to_owned(),
                vec![
                    ("test pkg größe().".to_owned(), vec![0, 3, 300], 1),
                    ("test pkg other#".to_owned(), vec![7, 200, 70_000, 0], 0),
                ],
                vec![(
                    "test pkg größe().".to_owned(),
                    "größe".to_owned(),
                    82,
                    vec![("test pkg other#".to_owned(), [false, true, false, true])],
                )],
            ),
            ("src/empty.rs".to_owned(), vec![], vec![]),
        ]
    );
}

#[test]
fn reader_accepts_every_encoding_the_wire_format_allows() {
    // Bytes written by hand from the protobuf encoding specification.
    let occurrence = [
        &[0x08, 0x05][..],                     // range = 5, unpacked
        &[0x12, 0x01, b'x'],                   // symbol = "x", replaced below
        &[0x0a, 0x03, 0x07, 0x96, 0x01],       // range += [7, 150], packed
        &[0x7d, 1, 2, 3, 4],                   // unknown field 15, 32-bit
        &[0x79, 1, 2, 3, 4, 5, 6, 7, 8],       // unknown field 15, 64-bit
        &[0xfa, 0xff, 0xff, 0xff, 0x0f, 0x00], // largest field number, empty string
        &[0x12, 0x01, b'y'],                   // symbol = "y", the last value wins
        &[0x18, 0x08],                         // symbol_roles = 8
    ]
    .concat();
    let document = [
        &[0x12, occurrence.len() as u8][..],
        &occurrence,
        &[0x0a, 0x04, b'a', b'.', b'r', b's'], // relative_path after the records it covers
    ]
    .concat();
    let index = [
        &[0x1a, 0x02, 0x0a, 0x00][..], // external_symbols, which Frigg skips
        &[0x12, document.len() as u8],
        &document,
    ]
    .concat();

    assert_eq!(
        decode(&index),
        Ok(vec![(
            "a.rs".to_owned(),
            vec![("y".to_owned(), vec![5, 7, 150], 8)],
            vec![],
        )])
    );
}

#[test]
fn typed_ranges_replace_the_deprecated_list() {
    let occurrence = |fields: &[u8]| {
        let document = [&[0x12, fields.len() as u8][..], fields].concat();
        let index = [&[0x12, document.len() as u8][..], &document].concat();
        let mut documents = decode(&index).expect("occurrence should decode");
        documents.remove(0).1.remove(0).1
    };

    // SingleLineRange { line: 4, end_character: 9 }, where the start is zero and so left out.
    assert_eq!(occurrence(&[0x42, 4, 0x08, 4, 0x18, 9]), vec![4, 0, 9]);
    // MultiLineRange { 4, 1, 6, 2 } with a different list form on either side.
    assert_eq!(
        occurrence(&[
            0x0a, 3, 7, 7, 7, 0x4a, 8, 0x08, 4, 0x10, 1, 0x18, 6, 0x20, 2, 0x0a, 1, 7
        ]),
        vec![4, 1, 6, 2]
    );
    // A field that a later schema adds to the message does not shift the numbers.
    assert_eq!(
        occurrence(&[0x42, 8, 0x08, 4, 0x10, 1, 0x18, 9, 0x20, 5]),
        vec![4, 1, 9]
    );
}

#[test]
fn reader_reports_where_malformed_input_breaks() {
    let cases: [(&[u8], usize, WireErrorReason); 8] = [
        // A document that claims far more bytes than the payload has.
        (
            &[0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
            10,
            WireErrorReason::Truncated,
        ),
        (&[0x12, 0x80], 1, WireErrorReason::Truncated),
        (&[0x79, 1, 2, 3], 1, WireErrorReason::Truncated),
        (&[0x00, 0x01], 0, WireErrorReason::InvalidFieldNumber),
        (&[0x0b], 0, WireErrorReason::InvalidWireType),
        // Ten bytes that still announce another one.
        (
            &[
                0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
            ],
            1,
            WireErrorReason::VarintOverflow,
        ),
        // The path of the only document is not UTF-8.
        (
            &[0x12, 0x04, 0x0a, 0x02, b'a', 0xff],
            5,
            WireErrorReason::InvalidUtf8,
        ),
        // The occurrence ends inside its own symbol although the payload goes on.
        (
            &[0x12, 0x05, 0x12, 0x02, 0x12, 0x03, b'a', 0x08, 0x01],
            6,
            WireErrorReason::Truncated,
        ),
    ];

    for (payload, offset, reason) in cases {
        assert_eq!(
            decode(payload),
            Err(WireError { offset, reason }),
            "{payload:x?}"
        );
    }
}

#[test]
fn damaged_input_never_panics() {
    let valid = sample_index();
    for length in 0..valid.len() {
        let _ = decode(&valid[..length]);
    }
    for index in 0..valid.len() {
        for value in [0x00, 0x01, 0x7f, 0x80, 0xff, valid[index] ^ 0x08] {
            let mut damaged = valid.clone();
            damaged[index] = value;
            let _ = decode(&damaged);
        }
    }
}
