//! Unit tests for symbol-graph relation traversal, heuristic hints, SCIP ingest validation, and precise navigation selection.

use std::io::{self, Cursor, Read, Seek, SeekFrom};

use super::scip::{
    ScipDocument, ScipMetadata, ScipOccurrence, ScipRange, ScipRelationship, ScipSymbol,
    ScipSymbolKind, ScipWriter,
};
use super::*;

fn symbol(symbol_id: &str, display_name: &str, kind: &str, path: &str, line: usize) -> SymbolNode {
    SymbolNode::new(symbol_id, "repo-001", display_name, kind, path, line)
}

/// Adds one artifact in its own overlay.
fn add(
    graph: &mut SymbolGraph,
    repository_id: &str,
    artifact_label: &str,
    encoding: ScipEncoding,
    payload: &[u8],
    budgets: ScipResourceBudgets,
) -> ScipIngestResult<ScipIngestSummary> {
    let mut overlay = graph.scip_overlay(repository_id);
    let result = overlay.add(artifact_label, encoding, Cursor::new(payload), budgets);
    overlay.finish();
    result
}

fn add_json(
    graph: &mut SymbolGraph,
    repository_id: &str,
    artifact_label: &str,
    payload: &[u8],
) -> ScipIngestResult<ScipIngestSummary> {
    let budgets = ScipResourceBudgets::unbounded();
    add_json_with_budgets(graph, repository_id, artifact_label, payload, budgets)
}

fn add_json_with_budgets(
    graph: &mut SymbolGraph,
    repository_id: &str,
    artifact_label: &str,
    payload: &[u8],
    budgets: ScipResourceBudgets,
) -> ScipIngestResult<ScipIngestSummary> {
    let encoding = ScipEncoding::Json;
    add(
        graph,
        repository_id,
        artifact_label,
        encoding,
        payload,
        budgets,
    )
}

fn add_protobuf(
    graph: &mut SymbolGraph,
    repository_id: &str,
    artifact_label: &str,
    payload: &[u8],
) -> ScipIngestResult<ScipIngestSummary> {
    let (encoding, budgets) = (ScipEncoding::Protobuf, ScipResourceBudgets::unbounded());
    add(
        graph,
        repository_id,
        artifact_label,
        encoding,
        payload,
        budgets,
    )
}

#[test]
fn relation_traversal_registers_symbols_and_relations_deterministically() {
    let mut graph = SymbolGraph::default();
    graph.register_symbols([
        symbol("sym-class-user", "User", "class", "src/user.php", 3),
        symbol("sym-method-save", "save", "method", "src/user.php", 5),
        symbol(
            "sym-method-validate",
            "validate",
            "method",
            "src/user.php",
            9,
        ),
        symbol("sym-const-limit", "LIMIT", "constant", "src/user.php", 12),
    ]);

    assert_eq!(graph.symbol_count(), 4);

    assert!(
        graph
            .add_relation("sym-method-save", "sym-class-user", RelationKind::DefinedIn)
            .expect("defined_in insertion should succeed")
    );
    assert!(
        graph
            .add_relation(
                "sym-method-save",
                "sym-method-validate",
                RelationKind::Calls
            )
            .expect("calls insertion should succeed")
    );
    assert!(
        graph
            .add_relation("sym-method-save", "sym-const-limit", RelationKind::RefersTo)
            .expect("refers_to insertion should succeed")
    );

    assert!(
        !graph
            .add_relation(
                "sym-method-save",
                "sym-method-validate",
                RelationKind::Calls
            )
            .expect("duplicate calls edge should be deduplicated")
    );

    assert_eq!(graph.relation_count(), 3);

    let outgoing = graph.outgoing_relations("sym-method-save");
    assert_eq!(
        outgoing,
        vec![
            SymbolRelation {
                from_symbol: "sym-method-save".to_string(),
                to_symbol: "sym-class-user".to_string(),
                relation: RelationKind::DefinedIn,
            },
            SymbolRelation {
                from_symbol: "sym-method-save".to_string(),
                to_symbol: "sym-const-limit".to_string(),
                relation: RelationKind::RefersTo,
            },
            SymbolRelation {
                from_symbol: "sym-method-save".to_string(),
                to_symbol: "sym-method-validate".to_string(),
                relation: RelationKind::Calls,
            },
        ]
    );

    let incoming = graph.incoming_relations("sym-method-validate");
    assert_eq!(
        incoming,
        vec![SymbolRelation {
            from_symbol: "sym-method-save".to_string(),
            to_symbol: "sym-method-validate".to_string(),
            relation: RelationKind::Calls,
        }]
    );

    let outgoing_neighbors = graph.outgoing_adjacency("sym-method-save");
    assert_eq!(
        outgoing_neighbors
            .iter()
            .map(|adjacent| (adjacent.relation, adjacent.symbol.symbol_id.clone()))
            .collect::<Vec<_>>(),
        vec![
            (RelationKind::DefinedIn, "sym-class-user".to_string()),
            (RelationKind::RefersTo, "sym-const-limit".to_string()),
            (RelationKind::Calls, "sym-method-validate".to_string()),
        ]
    );
}

#[test]
fn relation_traversal_requires_pre_registered_symbols() {
    let mut graph = SymbolGraph::default();
    graph.register_symbol(symbol(
        "sym-existing",
        "existing",
        "function",
        "src/lib.rs",
        1,
    ));

    let from_error = graph
        .add_relation("sym-missing", "sym-existing", RelationKind::RefersTo)
        .expect_err("missing source symbol should fail relation insertion");
    assert_eq!(
        from_error,
        SymbolGraphError::UnknownFromSymbol("sym-missing".to_string())
    );

    let to_error = graph
        .add_relation("sym-existing", "sym-also-missing", RelationKind::RefersTo)
        .expect_err("missing target symbol should fail relation insertion");
    assert_eq!(
        to_error,
        SymbolGraphError::UnknownToSymbol("sym-also-missing".to_string())
    );
}

#[test]
fn relation_traversal_register_symbol_upserts_existing_entry() {
    let mut graph = SymbolGraph::default();

    assert!(graph.register_symbol(symbol("sym-user", "User", "struct", "src/user.rs", 3,)));

    assert!(!graph.register_symbol(symbol(
        "sym-user",
        "UserRenamed",
        "struct",
        "src/user.rs",
        44,
    )));

    let symbol = graph
        .symbol("sym-user")
        .expect("registered symbol should be queryable");
    assert_eq!(symbol.display_name, "UserRenamed");
    assert_eq!(symbol.line, 44);
    assert_eq!(graph.symbol_count(), 1);
}

#[test]
fn heuristic_relation_hints_are_confidence_ranked_and_deterministic() {
    let mut graph = SymbolGraph::default();
    graph.register_symbols([
        symbol("sym-target", "User", "class", "src/user.php", 3),
        symbol("sym-calls", "save", "method", "src/service.php", 11),
        symbol("sym-contains", "Service", "class", "src/service.php", 1),
        symbol("sym-defined-in", "User", "class", "src/user.php", 3),
    ]);

    assert!(
        graph
            .add_relation("sym-calls", "sym-target", RelationKind::Calls)
            .expect("calls relation should be accepted")
    );
    assert!(
        graph
            .add_relation("sym-contains", "sym-target", RelationKind::Contains)
            .expect("contains relation should be accepted")
    );
    assert!(
        graph
            .add_relation("sym-defined-in", "sym-target", RelationKind::DefinedIn)
            .expect("defined_in relation should be accepted")
    );

    let first = graph.heuristic_relation_hints_for_target("sym-target");
    let second = graph.heuristic_relation_hints_for_target("sym-target");

    assert_eq!(first, second, "hint ordering should be deterministic");
    assert_eq!(
        first
            .iter()
            .map(|hint| (hint.source_symbol.symbol_id.clone(), hint.confidence))
            .collect::<Vec<_>>(),
        vec![
            ("sym-calls".to_string(), HeuristicConfidence::High),
            ("sym-contains".to_string(), HeuristicConfidence::Medium),
            ("sym-defined-in".to_string(), HeuristicConfidence::Low),
        ]
    );
}

#[test]
fn scip_ingest_maps_and_persists_normalized_records() {
    let mut graph = SymbolGraph::default();
    let payload = br#"{
          "documents": [
            {
              "relative_path": "src/a.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg a#User", "range": [0, 7, 11], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg a#User", "range": [1, 18, 22], "symbol_roles": 8 }
              ],
              "symbols": [
                {
                  "symbol": "scip-rust pkg a#User",
                  "display_name": "User",
                  "kind": "struct",
                  "relationships": [
                    { "symbol": "scip-rust pkg a#Entity", "is_reference": true },
                    { "symbol": "scip-rust pkg a#Entity", "is_implementation": true }
                  ]
                }
              ]
            },
            {
              "relative_path": "src/base.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg a#Entity", "range": [0, 11, 17], "symbol_roles": 1 }
              ],
              "symbols": [
                { "symbol": "scip-rust pkg a#Entity", "display_name": "Entity", "kind": 7, "relationships": [] }
              ]
            }
          ]
        }"#;

    let summary = add_json(&mut graph, "repo-001", "fixture:scip.json", payload)
        .expect("valid scip payload should ingest successfully");
    assert_eq!(summary.documents_ingested, 2);
    assert_eq!(summary.symbols_upserted, 2);
    assert_eq!(summary.occurrences_upserted, 3);
    assert_eq!(summary.relationships_upserted, 2);

    let counts = graph.precise_counts();
    assert_eq!(counts.symbols, 2);
    assert_eq!(counts.occurrences, 3);
    assert_eq!(counts.relationships, 2);

    let user_symbol = graph
        .precise_symbol("repo-001", "scip-rust pkg a#User")
        .expect("expected precise symbol");
    assert_eq!(user_symbol.display_name, "User");
    assert_eq!(user_symbol.kind, "struct");

    let user_occurrences = graph.precise_occurrences_for_symbol("repo-001", "scip-rust pkg a#User");
    assert_eq!(
        user_occurrences
            .iter()
            .map(|occurrence| {
                (
                    occurrence.path.clone(),
                    occurrence.range.start_line,
                    occurrence.range.start_column,
                    occurrence.symbol_roles,
                )
            })
            .collect::<Vec<_>>(),
        vec![
            ("src/a.rs".to_string(), 1, 8, 1),
            ("src/a.rs".to_string(), 2, 19, 8),
        ]
    );

    let user_references = graph.precise_references_for_symbol("repo-001", "scip-rust pkg a#User");
    assert_eq!(user_references.len(), 1);
    assert_eq!(user_references[0].range.start_line, 2);
    assert!(!user_references[0].is_definition());

    let relationships = graph.precise_relationships_from_symbol("repo-001", "scip-rust pkg a#User");
    assert_eq!(
        relationships
            .iter()
            .map(|relationship| relationship.kind)
            .collect::<Vec<_>>(),
        vec![
            PreciseRelationshipKind::Reference,
            PreciseRelationshipKind::Implementation
        ]
    );
}

#[test]
fn scip_protobuf_ingest_maps_and_persists_normalized_records() {
    let mut graph = SymbolGraph::default();
    let metadata = ScipMetadata {
        tool_name: "frigg-test",
        tool_version: "1.0.0",
        project_root: "file:///fixture",
    };
    let mut writer = ScipWriter::new(Vec::new(), &metadata).expect("metadata should serialize");
    writer
        .write_document(&ScipDocument {
            language: "rust",
            relative_path: "src/a.rs",
            occurrences: &[
                ScipOccurrence {
                    symbol: "scip-rust pkg a#User",
                    range: ScipRange::on_line(0, 7, 11),
                    symbol_roles: 1,
                },
                ScipOccurrence {
                    symbol: "scip-rust pkg a#User",
                    range: ScipRange::on_line(1, 18, 22),
                    symbol_roles: 8,
                },
            ],
            symbols: &[ScipSymbol {
                symbol: "scip-rust pkg a#User",
                display_name: "User",
                kind: ScipSymbolKind::Class,
                relationships: &[
                    ScipRelationship {
                        symbol: "scip-rust pkg a#Entity",
                        is_reference: true,
                        ..ScipRelationship::default()
                    },
                    ScipRelationship {
                        symbol: "scip-rust pkg a#Entity",
                        is_implementation: true,
                        ..ScipRelationship::default()
                    },
                ],
            }],
        })
        .expect("document should serialize");
    writer
        .write_document(&ScipDocument {
            language: "rust",
            relative_path: "src/base.rs",
            occurrences: &[ScipOccurrence {
                symbol: "scip-rust pkg a#Entity",
                range: ScipRange::on_line(0, 11, 17),
                symbol_roles: 1,
            }],
            symbols: &[ScipSymbol {
                symbol: "scip-rust pkg a#Entity",
                display_name: "Entity",
                kind: ScipSymbolKind::Class,
                relationships: &[],
            }],
        })
        .expect("document should serialize");
    let payload = writer.finish().expect("index should serialize");

    let summary = add_protobuf(&mut graph, "repo-001", "fixture:scip.scip", &payload)
        .expect("valid protobuf scip payload should ingest successfully");
    assert_eq!(summary.documents_ingested, 2);
    assert_eq!(summary.symbols_upserted, 2);
    assert_eq!(summary.occurrences_upserted, 3);
    assert_eq!(summary.relationships_upserted, 2);

    let counts = graph.precise_counts();
    assert_eq!(counts.symbols, 2);
    assert_eq!(counts.occurrences, 3);
    assert_eq!(counts.relationships, 2);

    let relationships = graph.precise_relationships_from_symbol("repo-001", "scip-rust pkg a#User");
    assert_eq!(
        relationships
            .iter()
            .map(|relationship| relationship.kind)
            .collect::<Vec<_>>(),
        vec![
            PreciseRelationshipKind::Reference,
            PreciseRelationshipKind::Implementation
        ]
    );
}

/// An index of 40 documents, of which one is larger than a piece in tests.
fn index_of_several_pieces() -> Vec<u8> {
    let metadata = ScipMetadata {
        tool_name: "frigg-test",
        tool_version: "1.0.0",
        project_root: "file:///fixture",
    };
    let mut writer = ScipWriter::new(Vec::new(), &metadata).expect("metadata should serialize");
    for number in 0..40 {
        let own = format!("scip-rust pkg own{number}#");
        let mut occurrences = vec![ScipOccurrence {
            symbol: "scip-rust pkg shared#",
            range: ScipRange::on_line(number, 4, 10),
            symbol_roles: 8,
        }];
        let own_count = if number == 20 { 50 } else { 1 };
        occurrences.extend((0..own_count).map(|line| ScipOccurrence {
            symbol: &own,
            range: ScipRange::on_line(100 + line, 0, 3),
            symbol_roles: 1,
        }));
        writer
            .write_document(&ScipDocument {
                language: "rust",
                relative_path: &format!("src/{number:02}.rs"),
                occurrences: &occurrences,
                symbols: &[],
            })
            .expect("document should serialize");
    }
    writer.finish().expect("index should serialize")
}

#[test]
fn scip_columns_in_utf16_units_or_characters_become_bytes() {
    let source = "let size;\nlet a = \"é😀\"; größe(a);\n";
    // How indexes number what their columns count, and where these say that `größe` and the last `a` are.
    for (unit, [name, argument]) in [
        (1, [(18, 25), (26, 27)]),
        (2, [(15, 20), (21, 22)]),
        (3, [(14, 19), (20, 21)]),
    ] {
        let on_line = |line, (start, end)| ScipRange::on_line(line, start, end);
        let ranges = [
            on_line(0, (4, 8)),
            on_line(1, (4, 5)),
            on_line(1, name),
            on_line(1, argument),
        ];
        let occurrences = ranges.map(|range| ScipOccurrence {
            symbol: "test name.",
            range,
            symbol_roles: 0,
        });
        let metadata = ScipMetadata {
            tool_name: "test",
            tool_version: "1",
            project_root: "file:///fixture",
        };
        let mut writer = ScipWriter::new(Vec::new(), &metadata).expect("metadata should serialize");
        writer
            .write_document(&ScipDocument {
                language: "typescript",
                relative_path: "src/app.ts",
                occurrences: &occurrences,
                symbols: &[],
            })
            .expect("document should serialize");
        let mut payload = writer.finish().expect("index should serialize");
        // The unit is the last field, and Frigg itself writes 1.
        assert_eq!(payload.last(), Some(&1));
        *payload.last_mut().expect("index is not empty") = unit;

        let read = |path: &str| (path == "src/app.ts").then(|| source.to_owned());
        let mut graph = SymbolGraph::default();
        let mut overlay = graph.scip_overlay("repo-001");
        overlay.read_source = Some(&read);
        overlay
            .add(
                "app.scip",
                ScipEncoding::Protobuf,
                Cursor::new(&payload),
                ScipResourceBudgets::unbounded(),
            )
            .expect("index should be read");
        overlay.finish();
        let found = graph.precise_occurrences_for_file("repo-001", "src/app.ts");
        let found = found.iter().map(|occurrence| {
            let range = &occurrence.range;
            let line = source.lines().nth(range.start_line - 1);
            line.and_then(|line| line.get(range.start_column - 1..range.end_column - 1))
        });
        let names = ["size", "a", "größe", "a"].map(Some);
        assert_eq!(found.collect::<Vec<_>>(), names, "unit {unit}");
    }
}

#[test]
fn scip_protobuf_documents_of_several_pieces_share_symbols() {
    let mut graph = SymbolGraph::default();
    let summary = add_protobuf(
        &mut graph,
        "repo-001",
        "pieces.scip",
        &index_of_several_pieces(),
    )
    .expect("index should ingest");
    assert_eq!(
        (summary.documents_ingested, summary.occurrences_upserted),
        (40, 129)
    );

    let places = |symbol: &str| {
        graph
            .precise_occurrences_for_symbol("repo-001", symbol)
            .iter()
            .map(|found| (found.path.to_string(), found.range.start_line))
            .collect::<Vec<_>>()
    };
    let expected = (0..40)
        .map(|number| (format!("src/{number:02}.rs"), number + 1))
        .collect::<Vec<_>>();
    assert_eq!(places("scip-rust pkg shared#"), expected);
    assert_eq!(
        places("scip-rust pkg own39#"),
        [("src/39.rs".to_owned(), 101)]
    );
    assert_eq!(places("scip-rust pkg own20#").len(), 50);
}

#[test]
fn scip_file_that_shrinks_while_it_is_read_fails_and_leaves_no_trace() {
    /// Bytes of a file that had `size` bytes when its size was asked for.
    struct Shrunk<'a> {
        bytes: Cursor<&'a [u8]>,
        size: u64,
    }
    impl Read for Shrunk<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.bytes.read(buffer)
        }
    }
    impl Seek for Shrunk<'_> {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            match position {
                SeekFrom::End(0) => Ok(self.size),
                _ => self.bytes.seek(position),
            }
        }
    }

    let index = index_of_several_pieces();
    let mut graph = SymbolGraph::default();
    // Between documents, within the last one, and before the first one.
    for left in [index.len() / 2, index.len() - 1, 0] {
        let mut overlay = graph.scip_overlay("repo-001");
        let error = overlay
            .add(
                "shrunk.scip",
                ScipEncoding::Protobuf,
                Shrunk {
                    bytes: Cursor::new(&index[..left]),
                    size: index.len() as u64,
                },
                ScipResourceBudgets::unbounded(),
            )
            .expect_err("a file without its end should fail");
        overlay.finish();
        assert!(
            matches!(error, ScipIngestError::ReadFailed { .. }),
            "{left} bytes left: {error}"
        );
        assert_eq!(graph.precise_counts().occurrences, 0);
    }
}

#[test]
fn precise_navigation_symbol_selection_is_deterministic() {
    let mut graph = SymbolGraph::default();
    let payload = br#"{
          "documents": [
            {
              "relative_path": "src/a.rs",
              "occurrences": [],
              "symbols": [
                { "symbol": "scip-rust pkg a#User", "display_name": "User", "kind": "struct", "relationships": [] },
                { "symbol": "scip-rust pkg a#user_lower", "display_name": "user", "kind": "struct", "relationships": [] }
              ]
            }
          ]
        }"#;
    add_json(
        &mut graph,
        "repo-001",
        "fixture:precise-navigation.json",
        payload,
    )
    .expect("fixture payload should ingest");

    let exact = graph
        .matching_precise_symbols_for_navigation("repo-001", "scip-rust pkg a#User", "fallback")
        .into_iter()
        .next()
        .expect("exact symbol query should resolve");
    assert_eq!(exact.symbol, "scip-rust pkg a#User");

    let case_insensitive = graph
        .matching_precise_symbols_for_navigation("repo-001", "USER", "fallback")
        .into_iter()
        .next()
        .expect("case-insensitive display-name query should resolve");
    assert_eq!(case_insensitive.symbol, "scip-rust pkg a#User");

    let fallback = graph
        .matching_precise_symbols_for_navigation("repo-001", "missing", "user")
        .into_iter()
        .next()
        .expect("fallback display-name query should resolve");
    assert_eq!(fallback.symbol, "scip-rust pkg a#user_lower");

    let by_rank = graph
        .matching_precise_symbols_for_navigation("repo-001", "user", "USER_LOWER")
        .into_iter()
        .map(|matched| matched.symbol)
        .collect::<Vec<_>>();
    assert_eq!(
        by_rank,
        ["scip-rust pkg a#user_lower", "scip-rust pkg a#User"],
        "a match of the exact name comes first, and no symbol is listed twice"
    );

    assert!(
        graph
            .matching_precise_symbols_for_navigation("repo-001", "missing", "also-missing")
            .into_iter()
            .next()
            .is_none(),
        "missing query and fallback should return None"
    );
}

#[test]
fn precise_navigation_symbol_selection_matches_symbol_tail_when_display_name_is_missing() {
    let mut graph = SymbolGraph::default();
    let payload = br#"{
          "documents": [
            {
              "relative_path": "src/auth.ts",
              "occurrences": [
                {
                  "symbol": "scip-typescript npm app 1.0.0 src/auth.ts:requireServerUser.",
                  "range": [0, 6, 23],
                  "symbol_roles": 1
                }
              ],
              "symbols": [
                {
                  "symbol": "scip-typescript npm app 1.0.0 src/auth.ts:requireServerUser.",
                  "display_name": "",
                  "kind": "function",
                  "relationships": []
                }
              ]
            }
          ]
        }"#;
    add_json(
        &mut graph,
        "repo-001",
        "fixture:precise-navigation-tail.json",
        payload,
    )
    .expect("fixture payload should ingest");

    for query in ["requireServerUser", "RequireServerUser"] {
        let matched = graph
            .matching_precise_symbols_for_navigation("repo-001", query, "fallback")
            .into_iter()
            .next()
            .expect("symbol tail should resolve when display_name is missing");
        assert_eq!(
            matched.symbol,
            "scip-typescript npm app 1.0.0 src/auth.ts:requireServerUser."
        );
    }
}

#[test]
fn precise_navigation_location_selection_takes_the_occurrence_at_the_place() {
    let mut graph = SymbolGraph::default();
    let payload = br#"{
          "documents": [
            {
              "relative_path": "src/a.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg a#User", "range": [0, 7, 11], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg a#Entity", "range": [0, 13, 19], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg a#User", "range": [1, 18, 22], "symbol_roles": 8 },
                { "symbol": "scip-rust pkg a/", "range": [2, 0, 0], "symbol_roles": 1 }
              ],
              "symbols": [
                { "symbol": "scip-rust pkg a#User", "display_name": "User", "kind": "struct", "relationships": [] },
                { "symbol": "scip-rust pkg a#Entity", "display_name": "Entity", "kind": "struct", "relationships": [] },
                { "symbol": "scip-rust pkg a/", "display_name": "a", "kind": "module", "relationships": [] }
              ]
            }
          ]
        }"#;
    add_json(
        &mut graph,
        "repo-001",
        "fixture:precise-location.json",
        payload,
    )
    .expect("fixture payload should ingest");

    let at = |line, column| {
        let mut symbols =
            graph.precise_symbols_at_location("repo-001", "src/a.rs", line, Some(column));
        symbols.pop()
    };
    let containing = at(1, 9).expect("containing occurrence should resolve");
    assert_eq!(containing.symbol, "scip-rust pkg a#User");

    let later = at(1, 15).expect("later containing occurrence should resolve");
    assert_eq!(later.symbol, "scip-rust pkg a#Entity");

    let reference = at(2, 20).expect("reference occurrence should resolve");
    assert_eq!(reference.symbol, "scip-rust pkg a#User");

    // Between two names, beside the only name in a line, and where a module has an empty range.
    for (line, column) in [(1, 13), (2, 5), (2, 30), (3, 1)] {
        assert_eq!(at(line, column), None, "{line}:{column}");
    }
}

#[test]
fn scip_ingest_returns_typed_invalid_input_and_preserves_state() {
    let mut graph = SymbolGraph::default();
    let valid = br#"{
          "documents": [
            {
              "relative_path": "src/a.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg a#User", "range": [0, 7, 11], "symbol_roles": 1 }
              ],
              "symbols": [
                { "symbol": "scip-rust pkg a#User", "display_name": "User", "kind": "struct", "relationships": [] }
              ]
            }
          ]
        }"#;
    add_json(&mut graph, "repo-001", "fixture:valid.json", valid)
        .expect("valid ingest should succeed");
    let before = graph.precise_counts();

    let invalid = br#"{
          "documents": [
            {
              "relative_path": "src/a.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg a#User", "range": [0, 7], "symbol_roles": 8 }
              ],
              "symbols": []
            }
          ]
        }"#;
    let error = add_json(
        &mut graph,
        "repo-001",
        "fixture:invalid-range.json",
        invalid,
    )
    .expect_err("invalid range payload should fail with typed invalid-input error");
    assert_eq!(
            error,
            ScipIngestError::InvalidInput {
                diagnostic: ScipInvalidInputDiagnostic {
                    artifact_label: "fixture:invalid-range.json".to_string(),
                    code: ScipInvalidInputCode::InvalidRange,
                    message: "occurrence range for symbol 'scip-rust pkg a#User' in 'src/a.rs' must have 3 or 4 numbers".to_string(),
                    line: None,
                    column: None,
                }
            }
        );

    let after = graph.precise_counts();
    assert_eq!(
        before, after,
        "failed ingest must not mutate precise graph state"
    );
    assert_eq!(
        graph
            .precise_occurrences_for_symbol("repo-001", "scip-rust pkg a#User")
            .len(),
        1
    );
}

#[test]
fn scip_ingest_rejects_document_paths_that_escape_repository_root() {
    let mut graph = SymbolGraph::default();
    let before = graph.precise_counts();

    for (label, relative_path) in [
        ("fixture:parent-escape.json", "../outside.rs"),
        ("fixture:nested-parent-escape.json", "src/../../outside.rs"),
        ("fixture:absolute-escape.json", "/etc/passwd"),
        ("fixture:backslash-escape.json", r"..\\outside.rs"),
    ] {
        let payload = format!(
            r#"{{
              "documents": [
                {{
                  "relative_path": "{relative_path}",
                  "occurrences": [
                    {{ "symbol": "scip-rust pkg a#User", "range": [0, 7, 11], "symbol_roles": 1 }}
                  ],
                  "symbols": [
                    {{ "symbol": "scip-rust pkg a#User", "display_name": "User", "kind": "struct", "relationships": [] }}
                  ]
                }}
              ]
            }}"#
        );
        let error = add_json(&mut graph, "repo-001", label, payload.as_bytes())
            .expect_err("document path escaping the repository root should be rejected");
        assert!(
            matches!(
                error,
                ScipIngestError::InvalidInput { ref diagnostic }
                    if diagnostic.artifact_label == label
                        && diagnostic.code == ScipInvalidInputCode::InvalidDocumentPath
            ),
            "expected typed invalid-document-path error, got {error:?}"
        );
    }

    assert_eq!(
        before,
        graph.precise_counts(),
        "rejected document paths must not mutate precise graph state"
    );

    let normalized = br#"{
          "documents": [
            {
              "relative_path": "./src/a.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg a#User", "range": [0, 7, 11], "symbol_roles": 1 }
              ],
              "symbols": [
                { "symbol": "scip-rust pkg a#User", "display_name": "User", "kind": "struct", "relationships": [] }
              ]
            }
          ]
        }"#;
    add_json(
        &mut graph,
        "repo-001",
        "fixture:normalized.json",
        normalized,
    )
    .expect("repository-relative document path should ingest");
    assert_eq!(
        graph
            .precise_occurrences_for_symbol("repo-001", "scip-rust pkg a#User")
            .len(),
        1
    );
}

#[test]
fn scip_ingest_rejects_payload_budget_overflow_with_typed_error() {
    let mut graph = SymbolGraph::default();
    let payload = br#"{
          "documents": [],
          "padding": "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
        }"#;

    let error = add_json_with_budgets(
        &mut graph,
        "repo-001",
        "fixture:payload-budget.json",
        payload,
        ScipResourceBudgets {
            max_payload_bytes: 16,
            max_documents: usize::MAX,
            max_elapsed_ms: u64::MAX,
        },
    )
    .expect_err("oversized payload should fail with typed resource-budget error");
    assert_eq!(
        error,
        ScipIngestError::ResourceBudgetExceeded {
            diagnostic: ScipResourceBudgetDiagnostic {
                artifact_label: "fixture:payload-budget.json".to_string(),
                code: ScipResourceBudgetCode::PayloadBytes,
                message: "scip payload bytes exceed configured budget".to_string(),
                limit: 16,
                actual: u64::try_from(payload.len()).unwrap_or(u64::MAX),
            },
        }
    );
    assert_eq!(graph.precise_counts(), PreciseGraphCounts::default());
}

#[test]
fn scip_ingest_rejects_document_budget_overflow_with_typed_error() {
    let mut graph = SymbolGraph::default();
    let payload = br#"{
          "documents": [
            { "relative_path": "src/a.rs", "occurrences": [], "symbols": [] },
            { "relative_path": "src/b.rs", "occurrences": [], "symbols": [] }
          ]
        }"#;

    let error = add_json_with_budgets(
        &mut graph,
        "repo-001",
        "fixture:document-budget.json",
        payload,
        ScipResourceBudgets {
            max_payload_bytes: usize::MAX,
            max_documents: 1,
            max_elapsed_ms: u64::MAX,
        },
    )
    .expect_err("document overflow should fail with typed resource-budget error");
    assert_eq!(
        error,
        ScipIngestError::ResourceBudgetExceeded {
            diagnostic: ScipResourceBudgetDiagnostic {
                artifact_label: "fixture:document-budget.json".to_string(),
                code: ScipResourceBudgetCode::Documents,
                message: "scip document count exceeds configured budget".to_string(),
                limit: 1,
                actual: 2,
            },
        }
    );
    assert_eq!(graph.precise_counts(), PreciseGraphCounts::default());
}

#[test]
fn scip_ingest_rejects_zero_elapsed_budget_with_typed_error() {
    let mut graph = SymbolGraph::default();
    let payload = br#"{
          "documents": []
        }"#;

    let error = add_json_with_budgets(
        &mut graph,
        "repo-001",
        "fixture:elapsed-budget.json",
        payload,
        ScipResourceBudgets {
            max_payload_bytes: usize::MAX,
            max_documents: usize::MAX,
            max_elapsed_ms: 0,
        },
    )
    .expect_err("zero elapsed budget should fail deterministically");
    assert_eq!(
        error,
        ScipIngestError::ResourceBudgetExceeded {
            diagnostic: ScipResourceBudgetDiagnostic {
                artifact_label: "fixture:elapsed-budget.json".to_string(),
                code: ScipResourceBudgetCode::ElapsedMs,
                message: "scip ingest elapsed time budget is zero".to_string(),
                limit: 0,
                actual: 0,
            },
        }
    );
    assert_eq!(graph.precise_counts(), PreciseGraphCounts::default());
}

#[test]
fn scip_overlay_ingest_preserves_overlapping_same_file_precise_data() {
    let mut graph = SymbolGraph::default();
    let canary = br#"{
          "documents": [
            {
              "relative_path": "src/lib.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg repo#Service", "range": [0, 10, 17], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg repo#Impl", "range": [1, 11, 15], "symbol_roles": 1 }
              ],
              "symbols": [
                {
                  "symbol": "scip-rust pkg repo#Service",
                  "display_name": "Service",
                  "kind": "trait",
                  "relationships": []
                },
                {
                  "symbol": "scip-rust pkg repo#Impl",
                  "display_name": "Impl",
                  "kind": "struct",
                  "relationships": [
                    { "symbol": "scip-rust pkg repo#Service", "is_implementation": true }
                  ]
                }
              ]
            }
          ]
        }"#;
    add_json_with_budgets(
        &mut graph,
        "repo-001",
        "fixture:canary.json",
        canary,
        ScipResourceBudgets::default(),
    )
    .expect("canary overlay should ingest");

    let main = br#"{
          "documents": [
            {
              "relative_path": "src/lib.rs",
              "occurrences": [
                { "symbol": "rust-analyzer cargo repo 0.1.0 svc/Service#", "range": [0, 10, 17], "symbol_roles": 1 }
              ],
              "symbols": [
                {
                  "symbol": "rust-analyzer cargo repo 0.1.0 svc/Service#",
                  "display_name": "Service",
                  "kind": "trait",
                  "relationships": []
                }
              ]
            }
          ]
        }"#;
    add_json_with_budgets(
        &mut graph,
        "repo-001",
        "fixture:main.json",
        main,
        ScipResourceBudgets::default(),
    )
    .expect("main overlay should ingest");

    let matched = graph.matching_precise_symbols_for_navigation("repo-001", "Service", "Service");
    assert_eq!(matched.len(), 2);
    assert_eq!(
        matched[0].symbol,
        "rust-analyzer cargo repo 0.1.0 svc/Service#"
    );
    assert_eq!(matched[1].symbol, "scip-rust pkg repo#Service");
    assert!(
        graph
            .precise_symbol("repo-001", "scip-rust pkg repo#Service")
            .is_some(),
        "overlay ingest should preserve earlier same-file symbol namespace"
    );
    assert_eq!(
        graph.precise_relationships_from_symbol("repo-001", "scip-rust pkg repo#Impl"),
        vec![PreciseRelationshipRecord {
            repository_id: "repo-001".to_owned(),
            from_symbol: "scip-rust pkg repo#Impl".to_owned(),
            to_symbol: "scip-rust pkg repo#Service".to_owned(),
            kind: PreciseRelationshipKind::Implementation,
        }]
    );
}

#[test]
fn graphs_that_share_their_scip_data_answer_like_one_graph() {
    let index = |path: &str, symbols: [&str; 2]| {
        let [first, second] = symbols.map(|symbol| {
            serde_json::json!({"symbol": symbol, "display_name": "apply", "kind": 26, "relationships": [
                {"symbol": symbols[0], "is_implementation": true},
            ]})
        });
        let place = |symbol: &str, line: usize, roles: u32| serde_json::json!({"symbol": symbol, "range": [line, 4, 9], "symbol_roles": roles});
        let places = [
            place(symbols[0], 1, 1),
            place(symbols[1], 2, 1),
            place(symbols[0], 3, 0),
        ];
        let document = serde_json::json!({
            "relative_path": path, "symbols": [first, second], "occurrences": places,
        });
        serde_json::json!({ "documents": [document] }).to_string()
    };
    // In the order of the symbols, those of the one file are between those of the other.
    let files = [
        ("one.ts", ["pkg `a`.", "pkg `a`/z#"]),
        ("two.rs", ["pkg `a`/a#", "pkg `a`/a`/b#"]),
    ];
    let mut whole = SymbolGraph::default();
    let parts = files.map(|(path, symbols)| {
        let payload = index(path, symbols);
        let mut part = SymbolGraph::default();
        for graph in [&mut part, &mut whole] {
            add_json(graph, "repo-001", path, payload.as_bytes()).expect("the index is valid");
        }
        part
    });
    let shared = SymbolGraph::sharing_precise_data(&parts);

    let answers = |graph: &SymbolGraph| {
        let id = "repo-001";
        let mut answers = vec![
            format!("{:?}", graph.precise_counts()),
            format!("{:?}", graph.precise_symbols_for_repository(id)),
            format!(
                "{:?}",
                graph.matching_precise_symbols_for_navigation(id, "apply", "")
            ),
        ];
        for symbol in files.iter().flat_map(|(_, symbols)| symbols) {
            let kinds = [PreciseRelationshipKind::Implementation];
            answers.push(format!("{:?}", graph.precise_symbol(id, symbol)));
            answers.push(format!(
                "{:?}",
                graph.precise_occurrences_for_symbol(id, symbol)
            ));
            answers.push(format!(
                "{:?}",
                graph.precise_relationships_from_symbol(id, symbol)
            ));
            let to = graph.precise_relationships_to_symbol_by_kinds(id, symbol, &kinds);
            answers.push(format!("{to:?}"));
        }
        for (path, _) in files {
            let at_place = graph.precise_symbols_at_location(id, path, 3, Some(6));
            answers.push(format!("{at_place:?}"));
            answers.push(format!(
                "{:?}",
                graph.precise_occurrences_for_file(id, path)
            ));
        }
        answers
    };
    assert_eq!(answers(&shared), answers(&whole));
    let matching = shared.matching_precise_symbols_for_navigation("repo-001", "apply", "");
    let symbols = matching.iter().map(|record| record.symbol.as_str());
    let in_order = ["pkg `a`.", "pkg `a`/a#", "pkg `a`/a`/b#", "pkg `a`/z#"];
    assert_eq!(symbols.collect::<Vec<_>>(), in_order);
}

#[test]
fn scip_overlay_resolves_collisions_by_order_and_rolls_back_failed_artifacts() {
    let mut graph = SymbolGraph::default();
    // `src/b.rs` comes first in the file, but documents apply in path order, so its label wins.
    // Its second document repeats a site of the first one with fewer roles, and still wins.
    let first = br#"{ "documents": [
      { "relative_path": "src/b.rs",
        "occurrences": [
          { "symbol": "pkg T#", "range": [4, 0, 1], "symbol_roles": 9 },
          { "symbol": "pkg T#", "range": [2, 0, 1], "symbol_roles": 1 },
          { "symbol": "pkg T#", "range": [2, 0, 1], "symbol_roles": 8 }
        ],
        "symbols": [{ "symbol": "pkg T#", "display_name": "FromB", "kind": 7 }] },
      { "relative_path": "src/a.rs",
        "symbols": [{ "symbol": "pkg T#", "display_name": "FromA", "kind": 7 }] },
      { "relative_path": "./src/b.rs",
        "occurrences": [{ "symbol": "pkg T#", "range": [4, 0, 1], "symbol_roles": 0 }] }
    ] }"#;
    // Fails in its last document, after records that would have replaced everything above.
    let failing = br#"{ "documents": [
      { "relative_path": "src/b.rs",
        "occurrences": [
          { "symbol": "pkg T#", "range": [2, 0, 1], "symbol_roles": 1 },
          { "symbol": "pkg New#", "range": [9, 0, 1], "symbol_roles": 1 }
        ],
        "symbols": [{ "symbol": "pkg T#", "display_name": "Failed", "kind": 7,
          "relationships": [{ "symbol": "pkg New#", "is_reference": true }] }] },
      { "relative_path": "src/new.rs" },
      { "relative_path": "src/c.rs",
        "occurrences": [{ "symbol": "pkg T#", "range": [3, 5, 2, 0] }] }
    ] }"#;
    let last = br#"{ "documents": [
      { "relative_path": "src/a.rs",
        "occurrences": [{ "symbol": "pkg T#", "range": [0, 0, 1], "symbol_roles": 1 }],
        "symbols": [{ "symbol": "pkg U#", "display_name": "U", "kind": "Type Alias" }] }
    ] }"#;

    let (json, unbounded) = (ScipEncoding::Json, ScipResourceBudgets::unbounded());
    let mut overlay = graph.scip_overlay("repo-001");
    let summary = overlay
        .add("first.json", json, Cursor::new(first), unbounded)
        .expect("first artifact should ingest");
    assert_eq!(
        (summary.documents_ingested, summary.symbols_upserted),
        (3, 2)
    );
    assert_eq!(summary.occurrences_upserted, 4);
    // The old path and symbol tables are now sorted, not in insertion order. Rolling back
    // must keep even the strings stored after the lexicographically last one.
    overlay.finish();
    let mut overlay = graph.scip_overlay("repo-001");
    overlay
        .add("failing.json", json, Cursor::new(failing), unbounded)
        .expect_err("a range that ends before it starts should fail the artifact");
    overlay
        .add("last.json", json, Cursor::new(last), unbounded)
        .expect("an artifact after a failed one should ingest");
    overlay.finish();

    let label = |symbol: &str| {
        let record = graph.precise_symbol("repo-001", symbol)?;
        Some((record.display_name, record.kind))
    };
    assert_eq!(
        label("pkg T#"),
        Some(("FromB".to_owned(), "class".to_owned()))
    );
    assert_eq!(
        label("pkg U#"),
        Some(("U".to_owned(), "type_alias".to_owned()))
    );
    assert_eq!(label("pkg New#"), None);
    let sites = graph
        .precise_occurrences_for_symbol("repo-001", "pkg T#")
        .into_iter()
        .map(|item| (item.path, item.range.start_line, item.symbol_roles))
        .collect::<Vec<_>>();
    assert_eq!(
        sites,
        vec![
            ("src/a.rs".to_owned(), 1, 1),
            ("src/b.rs".to_owned(), 3, 8),
            ("src/b.rs".to_owned(), 5, 0),
        ]
    );
    assert_eq!(
        graph.precise_counts(),
        PreciseGraphCounts {
            symbols: 2,
            occurrences: 3,
            relationships: 0,
        }
    );
}

#[test]
fn precise_occurrences_keep_long_ranges_and_all_roles_across_edits() {
    let id = "repo";
    let load = |path, line| {
        let input = serde_json::json!({"documents": [{
            "relative_path": path,
            "occurrences": [
                {"symbol": "s", "range": [line, 600, line + 1, 0], "symbol_roles": 8},
                {"symbol": "s", "range": [line, 511, 574], "symbol_roles": 9},
                {"symbol": "s", "range": [line, 511, 575], "symbol_roles": 1},
                {"symbol": "s", "range": [line, 512, 514], "symbol_roles": 0},
                {"symbol": "s", "range": [line, 511, 512], "symbol_roles": 4294967295u32}
            ]
        }]})
        .to_string();
        let mut graph = SymbolGraph::default();
        add_json(&mut graph, id, "index", input.as_bytes()).expect("valid index");
        graph
    };
    let graph = load("b", 16_383)
        .with_documents_of(id, load("a", 16_384), &HashSet::new())
        .expect("added one file");
    let found = graph.precise_occurrences_for_symbol(id, "s");
    assert_eq!(found.len(), 10);
    for (path, line, rows) in [("a", 16_385, &found[..5]), ("b", 16_384, &found[5..])] {
        let places = rows.iter().map(|row| {
            assert_eq!(row.path, path);
            let r = &row.range;
            (
                r.start_line,
                r.start_column,
                r.end_line,
                r.end_column,
                row.symbol_roles,
            )
        });
        assert_eq!(
            places.collect::<Vec<_>>(),
            [
                (line, 512, line, 513, u32::MAX),
                (line, 512, line, 575, 9),
                (line, 512, line, 576, 1),
                (line, 513, line, 515, 0),
                (line, 601, line + 1, 1, 8),
            ]
        );
    }
}

/// Files change at random and are removed. Most symbols belong to one file, and some to several, as
/// namespaces do.
#[test]
fn replaced_documents_give_the_same_answers_as_loading_everything() {
    let id = "repo-001";
    let mut random = 7u32;
    let mut below = |limit: u32| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) % limit
    };
    let load = |documents: Vec<&serde_json::Value>| {
        let index = serde_json::json!({ "documents": documents }).to_string();
        let mut graph = SymbolGraph::default();
        add_json(&mut graph, id, "index", index.as_bytes()).expect("the index is valid");
        graph
    };
    let paths = (0..8).map(|file| format!("src/{file}.ex"));
    let paths = paths.collect::<Vec<_>>();
    let own = (0..8 * 4).map(|number| format!("pkg `f{}`/s{}#", number / 4, number % 4));
    let shared = (0..3).map(|number| format!("pkg n{number}/"));
    let symbols = own.chain(shared).collect::<Vec<_>>();
    let answers = |graph: &SymbolGraph| {
        let kinds = [PreciseRelationshipKind::Implementation];
        let mut answers = vec![
            format!("{:?}", graph.precise_counts()),
            format!("{:?}", graph.precise_symbols_for_repository(id)),
        ];
        for path in &paths {
            let places = graph.precise_occurrences_for_file(id, path);
            answers.push(format!("{places:?}"));
        }
        for symbol in &symbols {
            let to = graph.precise_relationships_to_symbol_by_kinds(id, symbol, &kinds);
            let from = graph.precise_relationships_from_symbol(id, symbol);
            let places = graph.precise_occurrences_for_symbol(id, symbol);
            answers.push(format!("{to:?} {from:?} {places:?}"));
        }
        for name in (0..6).map(|number| format!("Title{number}")) {
            let named = graph.matching_precise_symbols_for_navigation(id, &name, &name);
            answers.push(format!("{named:?}"));
        }
        answers
    };

    let mut files = BTreeMap::new();
    let mut kept = load(Vec::new());
    let mut replaced = 0;
    for step in 0..600 {
        let before = files.clone();
        for _ in 0..=below(3) {
            let file = below(8) as usize;
            if below(15) == 0 {
                files.remove(&paths[file]);
                continue;
            }
            let mut occurrences = Vec::new();
            let mut described = Vec::new();
            let namespace = 32
                + if below(20) == 0 {
                    below(3) as usize
                } else {
                    file % 3
                };
            for number in (file * 4..file * 4 + 4).chain([namespace]) {
                if number < 32 && below(2) == 0 {
                    continue;
                }
                // What files say about a namespace is nearly always the same.
                let is_plain = number >= 32 && below(20) > 0;
                let title = if is_plain { 0 } else { below(6) };
                let related = symbols[below(35) as usize].as_str();
                let related = serde_json::json!({"symbol": related, "is_implementation": true});
                described.push(serde_json::json!({
                    "symbol": symbols[number], "display_name": format!("title{title}"), "kind": 7,
                    "relationships": if is_plain { vec![] } else { vec![related] },
                }));
                occurrences.push((number, 1));
            }
            occurrences.extend((0..below(6)).map(|_| (below(35) as usize, 8)));
            let occurrences = occurrences.into_iter().map(|(number, roles)| {
                let place = [below(30), roles, 9];
                serde_json::json!({"symbol": symbols[number], "range": place, "symbol_roles": roles})
            });
            let document = serde_json::json!({
                "relative_path": paths[file], "symbols": described,
                "occurrences": occurrences.collect::<Vec<_>>(),
            });
            files.insert(paths[file].clone(), document);
        }
        let changed = files.iter();
        let changed = changed.filter(|(path, document)| before.get(*path) != Some(*document));
        let newer = load(changed.map(|(_, document)| document).collect());
        let outdated = before.iter();
        let outdated = outdated.filter(|(path, document)| files.get(*path) != Some(*document));
        let outdated = outdated.map(|(path, _)| path.clone()).collect();
        let all = load(files.values().collect());
        // Another graph with the same data stays as it is.
        let other = SymbolGraph::sharing_precise_data([&kept]);
        let unchanged = answers(&other);
        kept = match kept.with_documents_of(id, newer, &outdated) {
            Some(graph) => {
                replaced += 1;
                graph
            }
            None => all.clone(),
        };
        assert_eq!(answers(&kept), answers(&all), "step {step}");
        assert_eq!(answers(&other), unchanged, "step {step}");
    }
    assert!((300..590).contains(&replaced), "{replaced} of 600");
}
