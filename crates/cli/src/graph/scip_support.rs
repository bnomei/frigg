//! Validation of SCIP records and their application to the symbol graph.
//!
//! Opens JSON and protobuf indexes behind one interface, checks and normalizes one document at a
//! time, and applies symbols, occurrences, and relationships through the storage helpers.

use std::borrow::Cow;

use serde::Deserialize;

use super::scip::ScipSymbolKind;
use super::scip::reader::{
    ScipDocumentReader, ScipIndexReader, ScipKindRecord, ScipOccurrenceRecord, ScipRangeRecord,
    ScipRelationshipRecord, ScipSymbolRecord,
};
use super::scip::wire::WireError;
use super::*;

#[derive(Debug, Deserialize)]
struct ScipIndexJson<'a> {
    #[serde(default, borrow)]
    documents: Vec<ScipDocumentJson<'a>>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ScipDocumentJson<'a> {
    #[serde(borrow)]
    relative_path: Cow<'a, str>,
    #[serde(default, borrow)]
    occurrences: Vec<ScipOccurrenceRecord<'a>>,
    #[serde(default, borrow)]
    symbols: Vec<ScipSymbolRecord<'a>>,
}

/// Documents of one artifact. JSON is parsed up front; protobuf documents stay encoded until used.
pub(super) enum ScipDocuments<'a> {
    Json(Vec<ScipDocumentJson<'a>>),
    Protobuf(Vec<ScipDocumentReader<'a>>),
}

impl<'a> ScipDocuments<'a> {
    /// Finds the documents of a payload and checks their number against the budget.
    pub(super) fn open(
        artifact_label: &str,
        encoding: ScipPayloadEncoding,
        payload: &'a [u8],
        budgets: ScipResourceBudgets,
    ) -> ScipIngestResult<Self> {
        let check_count = |count: usize| {
            if count <= budgets.max_documents {
                return Ok(());
            }
            Err(resource_budget_exceeded(
                artifact_label,
                ScipResourceBudgetCode::Documents,
                "scip document count exceeds configured budget",
                u64::try_from(budgets.max_documents).unwrap_or(u64::MAX),
                u64::try_from(count).unwrap_or(u64::MAX),
            ))
        };
        match encoding {
            ScipPayloadEncoding::Json => {
                let index = serde_json::from_slice::<ScipIndexJson<'a>>(payload)
                    .map_err(|error| json_error(artifact_label, &error))?;
                check_count(index.documents.len())?;
                Ok(Self::Json(index.documents))
            }
            ScipPayloadEncoding::Protobuf => {
                let mut count = 0;
                for document in ScipIndexReader::new(payload) {
                    document.map_err(|error| wire_error(artifact_label, error))?;
                    count += 1;
                }
                check_count(count)?;
                let documents = ScipIndexReader::new(payload)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| wire_error(artifact_label, error))?;
                Ok(Self::Protobuf(documents))
            }
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Json(documents) => documents.len(),
            Self::Protobuf(documents) => documents.len(),
        }
    }

    /// Validates and normalizes one document into records ready for storage.
    pub(super) fn map(
        &self,
        repository_id: &str,
        artifact_label: &str,
        index: usize,
    ) -> ScipIngestResult<ParsedScipDocument> {
        match self {
            Self::Json(documents) => {
                let document = &documents[index];
                map_scip_document(
                    repository_id,
                    artifact_label,
                    &document.relative_path,
                    document.occurrences.iter().cloned().map(Ok),
                    document.symbols.iter().cloned().map(Ok),
                )
            }
            Self::Protobuf(documents) => {
                let document = documents[index];
                let relative_path = document
                    .relative_path()
                    .map_err(|error| wire_error(artifact_label, error))?;
                map_scip_document(
                    repository_id,
                    artifact_label,
                    relative_path,
                    document.occurrences(),
                    document.symbols(),
                )
            }
        }
    }
}

fn json_error(artifact_label: &str, error: &serde_json::Error) -> ScipIngestError {
    ScipIngestError::InvalidInput {
        diagnostic: ScipInvalidInputDiagnostic {
            artifact_label: artifact_label.to_owned(),
            code: ScipInvalidInputCode::JsonDecode,
            message: error.to_string(),
            line: Some(error.line()),
            column: Some(error.column()),
        },
    }
}

fn wire_error(artifact_label: &str, error: WireError) -> ScipIngestError {
    invalid_input(
        artifact_label,
        ScipInvalidInputCode::ProtobufDecode,
        error.to_string(),
    )
}

fn map_scip_document<'a>(
    repository_id: &str,
    artifact_label: &str,
    relative_path: &str,
    occurrence_records: impl Iterator<Item = Result<ScipOccurrenceRecord<'a>, WireError>>,
    symbol_records: impl Iterator<Item = Result<ScipSymbolRecord<'a>, WireError>>,
) -> ScipIngestResult<ParsedScipDocument> {
    let raw_path = relative_path.trim();
    if raw_path.is_empty() {
        return Err(invalid_input(
            artifact_label,
            ScipInvalidInputCode::MissingDocumentPath,
            "document.relative_path must not be empty",
        ));
    }
    let Some(path) = normalize_scip_document_relative_path(raw_path) else {
        return Err(invalid_input(
            artifact_label,
            ScipInvalidInputCode::InvalidDocumentPath,
            format!(
                "document.relative_path '{raw_path}' must be a repository-relative path \
                 without absolute roots or parent-directory escapes"
            ),
        ));
    };

    let mut occurrences = Vec::new();
    for record in occurrence_records {
        let record = record.map_err(|error| wire_error(artifact_label, error))?;
        occurrences.push(map_scip_occurrence(
            repository_id,
            artifact_label,
            &path,
            &record,
        )?);
    }
    occurrences.sort_by(precise_occurrence_order);
    occurrences.dedup();

    let mut symbols = Vec::new();
    let mut relationships = Vec::new();
    for record in symbol_records {
        let record = record.map_err(|error| wire_error(artifact_label, error))?;
        let symbol = record.symbol.trim();
        if symbol.is_empty() {
            return Err(invalid_input(
                artifact_label,
                ScipInvalidInputCode::MissingSymbol,
                format!("document '{path}' contains symbol info with empty symbol"),
            ));
        }
        symbols.push(PreciseSymbolRecord {
            repository_id: repository_id.to_owned(),
            symbol: symbol.to_owned(),
            display_name: record.display_name.trim().to_owned(),
            kind: normalize_scip_symbol_kind(record.kind.as_ref()),
        });
        for relationship in &record.relationships {
            map_scip_relationship(
                repository_id,
                artifact_label,
                &path,
                symbol,
                relationship,
                &mut relationships,
            )?;
        }
    }

    symbols.sort_by(precise_symbol_order);
    symbols.dedup();
    relationships.sort_by(precise_relationship_order);
    relationships.dedup();

    Ok(ParsedScipDocument {
        repository_id: repository_id.to_owned(),
        path,
        symbols,
        occurrences,
        relationships,
    })
}

fn normalize_scip_document_relative_path(path: &str) -> Option<String> {
    let candidate = path.replace('\\', "/");
    let mut normalized = std::path::PathBuf::new();
    for component in std::path::Path::new(&candidate).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(part) => normalized.push(part),
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return None,
        }
    }
    if normalized.as_os_str().is_empty() {
        return None;
    }
    Some(normalized.to_string_lossy().replace('\\', "/"))
}

fn normalize_scip_symbol_kind(kind: Option<&ScipKindRecord<'_>>) -> String {
    match kind {
        Some(ScipKindRecord::Number(value)) => i32::try_from(*value)
            .ok()
            .and_then(ScipSymbolKind::from_number)
            .map(|kind| kind.name().to_owned())
            .unwrap_or_else(|| format!("kind_{value}")),
        Some(ScipKindRecord::Text(value)) => {
            let normalized = value.trim();
            if normalized.is_empty() {
                "unknown".to_owned()
            } else {
                normalize_scip_kind_name(normalized)
            }
        }
        None => "unknown".to_owned(),
    }
}

fn normalize_scip_kind_name(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut previous_was_separator = false;
    let mut previous_was_lower_or_digit = false;

    for character in raw.chars() {
        if matches!(character, '_' | '-' | ' ' | '\t') {
            if !output.ends_with('_') && !output.is_empty() {
                output.push('_');
            }
            previous_was_separator = true;
            previous_was_lower_or_digit = false;
            continue;
        }

        if character.is_ascii_uppercase()
            && !output.is_empty()
            && !previous_was_separator
            && previous_was_lower_or_digit
        {
            output.push('_');
        }

        output.push(character.to_ascii_lowercase());
        previous_was_separator = false;
        previous_was_lower_or_digit = character.is_ascii_lowercase() || character.is_ascii_digit();
    }

    output
}

fn map_scip_occurrence(
    repository_id: &str,
    artifact_label: &str,
    path: &str,
    occurrence: &ScipOccurrenceRecord<'_>,
) -> ScipIngestResult<PreciseOccurrenceRecord> {
    let symbol = occurrence.symbol.trim();
    let symbol_roles = u32::try_from(occurrence.symbol_roles).map_err(|_| {
        invalid_input(
            artifact_label,
            ScipInvalidInputCode::InvalidRange,
            format!(
                "occurrence symbol_roles for symbol '{symbol}' in '{path}' must be non-negative"
            ),
        )
    })?;
    if symbol.is_empty() {
        return Err(invalid_input(
            artifact_label,
            ScipInvalidInputCode::MissingSymbol,
            format!("occurrence in '{path}' has empty symbol"),
        ));
    }
    Ok(PreciseOccurrenceRecord {
        repository_id: repository_id.to_owned(),
        path: path.to_owned(),
        symbol: symbol.to_owned(),
        range: map_scip_range(artifact_label, path, symbol, &occurrence.range)?,
        symbol_roles,
    })
}

fn map_scip_range(
    artifact_label: &str,
    path: &str,
    symbol: &str,
    range: &ScipRangeRecord,
) -> ScipIngestResult<PreciseRange> {
    let invalid_range = |message: String| {
        invalid_input(artifact_label, ScipInvalidInputCode::InvalidRange, message)
    };
    let (start_line, start_column, end_line, end_column) = match range.values() {
        Some(&[line, start_column, end_column]) => (line, start_column, line, end_column),
        Some(&[start_line, start_column, end_line, end_column]) => {
            (start_line, start_column, end_line, end_column)
        }
        _ => {
            return Err(invalid_range(format!(
                "occurrence range for symbol '{symbol}' in '{path}' must have 3 or 4 numbers"
            )));
        }
    };
    // SCIP counts from zero and Frigg from one.
    let one_based = |value: i64| {
        usize::try_from(value)
            .map(|value| value.saturating_add(1))
            .map_err(|_| {
                invalid_range(format!(
                    "occurrence range for symbol '{symbol}' in '{path}' must not be negative"
                ))
            })
    };
    let mapped = PreciseRange {
        start_line: one_based(start_line)?,
        start_column: one_based(start_column)?,
        end_line: one_based(end_line)?,
        end_column: one_based(end_column)?,
    };

    if (mapped.end_line, mapped.end_column) < (mapped.start_line, mapped.start_column) {
        return Err(invalid_range(format!(
            "occurrence range for symbol '{symbol}' in '{path}' has end before start"
        )));
    }

    Ok(mapped)
}

/// Adds one record per flag that the relationship sets.
fn map_scip_relationship(
    repository_id: &str,
    artifact_label: &str,
    path: &str,
    source_symbol: &str,
    relationship: &ScipRelationshipRecord<'_>,
    mapped: &mut Vec<PreciseRelationshipRecord>,
) -> ScipIngestResult<()> {
    let target_symbol = relationship.symbol.trim();
    if target_symbol.is_empty() {
        return Err(invalid_input(
            artifact_label,
            ScipInvalidInputCode::MissingSymbol,
            format!(
                "relationship for symbol '{source_symbol}' in '{path}' has empty target symbol"
            ),
        ));
    }

    let kinds = [
        (
            relationship.is_definition,
            PreciseRelationshipKind::Definition,
        ),
        (
            relationship.is_reference,
            PreciseRelationshipKind::Reference,
        ),
        (
            relationship.is_implementation,
            PreciseRelationshipKind::Implementation,
        ),
        (
            relationship.is_type_definition,
            PreciseRelationshipKind::TypeDefinition,
        ),
    ];
    if kinds.iter().all(|(is_set, _)| !is_set) {
        return Err(invalid_input(
            artifact_label,
            ScipInvalidInputCode::InvalidRelationship,
            format!(
                "relationship for symbol '{source_symbol}' in '{path}' must set at least one relationship flag"
            ),
        ));
    }
    for (_, kind) in kinds.into_iter().filter(|(is_set, _)| *is_set) {
        mapped.push(PreciseRelationshipRecord {
            repository_id: repository_id.to_owned(),
            from_symbol: source_symbol.to_owned(),
            to_symbol: target_symbol.to_owned(),
            kind,
        });
    }
    Ok(())
}

/// Applies one mapped document in replace or overlay mode.
pub(super) fn apply_scip_document(
    graph: &mut SymbolGraph,
    document: &ParsedScipDocument,
    mode: ScipFileIngestMode,
) {
    let (repository_id, path) = (&document.repository_id, &document.path);
    match mode {
        ScipFileIngestMode::Replace => {
            replace_precise_occurrences_for_file(graph, repository_id, path, &document.occurrences);
            replace_precise_symbols_for_file(graph, repository_id, path, &document.symbols);
            replace_precise_relationships_for_file(
                graph,
                repository_id,
                path,
                &document.relationships,
            );
        }
        ScipFileIngestMode::Overlay => {
            overlay_precise_occurrences_for_file(graph, repository_id, path, &document.occurrences);
            overlay_precise_symbols_for_file(graph, repository_id, path, &document.symbols);
            overlay_precise_relationships_for_file(
                graph,
                repository_id,
                path,
                &document.relationships,
            );
        }
    }
}
