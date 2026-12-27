//! SCIP ingest: validates records and adds them to the compact precise store.
//!
//! A [`ScipOverlay`] takes artifacts one at a time. It decodes documents straight into the arrays
//! of the store, so neither an object tree nor a copy of the index exists in between.

use std::borrow::Cow;
use std::time::Instant;

use serde::Deserialize;

use super::precise_store::{
    Partition, PreciseRepository, StoredOccurrence, StoredRelationship, SymbolDescription,
    SymbolLabels,
};
use super::scip::ScipSymbolKind;
use super::scip::reader::{
    ScipIndexReader, ScipKindRecord, ScipOccurrenceRecord, ScipRangeRecord, ScipRelationshipRecord,
    ScipSymbolRecord,
};
use super::scip::wire::WireError;
use super::string_table::{Interner, TableFull};
use super::*;

#[derive(Debug, Deserialize)]
struct ScipIndexJson<'a> {
    #[serde(default, borrow)]
    documents: Vec<ScipDocumentJson<'a>>,
}

#[derive(Debug, Deserialize)]
struct ScipDocumentJson<'a> {
    #[serde(borrow)]
    relative_path: Cow<'a, str>,
    #[serde(default, borrow)]
    occurrences: Vec<ScipOccurrenceRecord<'a>>,
    #[serde(default, borrow)]
    symbols: Vec<ScipSymbolRecord<'a>>,
}

/// Adds SCIP artifacts to a repository of a [`SymbolGraph`].
///
/// Artifacts merge with what the graph already holds. Where two describe the same symbol or
/// occurrence, the later one wins, and within an artifact the document with the greater path does.
/// An artifact that fails leaves no trace. Call [`ScipOverlay::finish`] to make the data visible.
#[must_use = "the repository has no precise data until `finish` is called"]
pub struct ScipOverlay<'g> {
    target: &'g mut PreciseRepository,
    paths: Interner,
    symbols: Interner,
    labels: Interner,
    symbol_labels: Vec<Option<SymbolLabels>>,
    /// In the order they were added.
    local_descriptions: Vec<SymbolDescription>,
    /// Grouped into `runs`, and sorted and distinct within a run.
    occurrences: Vec<StoredOccurrence>,
    runs: Vec<OccurrenceRun>,
    relationships: Vec<StoredRelationship>,
    /// Symbol information of the artifact being added, in document order.
    descriptions: Vec<SymbolDescription>,
}

/// Occurrences of one document, which end at `end` and start where the previous run ends.
struct OccurrenceRun {
    path: u32,
    end: u32,
}

/// Lengths of the growing collections, to return to when an artifact fails.
struct Checkpoint {
    paths: usize,
    symbols: usize,
    labels: usize,
    occurrences: usize,
    runs: usize,
    relationships: usize,
}

impl<'g> ScipOverlay<'g> {
    pub(super) fn new(target: &'g mut PreciseRepository) -> Self {
        let stored = std::mem::take(target);
        let runs = (0..)
            .zip(stored.occurrences_by_path.ends())
            .map(|(path, end)| OccurrenceRun { path, end: *end })
            .collect();
        Self {
            target,
            paths: Interner::new(stored.paths),
            symbols: Interner::new(stored.symbols),
            labels: Interner::new(stored.labels),
            symbol_labels: stored.symbol_labels,
            local_descriptions: stored.local_descriptions,
            occurrences: stored.occurrences,
            runs,
            relationships: stored.relationships,
            descriptions: Vec::new(),
        }
    }

    /// Adds one artifact, or returns why it was refused and keeps the data as it was.
    pub fn add(
        &mut self,
        artifact_label: &str,
        encoding: ScipEncoding,
        payload: &[u8],
        budgets: ScipResourceBudgets,
    ) -> ScipIngestResult<ScipIngestSummary> {
        let checkpoint = Checkpoint {
            paths: self.paths.len(),
            symbols: self.symbols.len(),
            labels: self.labels.len(),
            occurrences: self.occurrences.len(),
            runs: self.runs.len(),
            relationships: self.relationships.len(),
        };
        let result = self.add_documents(artifact_label, encoding, payload, budgets);
        if result.is_ok() {
            self.apply_descriptions();
        } else {
            self.paths.truncate(checkpoint.paths);
            self.symbols.truncate(checkpoint.symbols);
            self.labels.truncate(checkpoint.labels);
            self.occurrences.truncate(checkpoint.occurrences);
            self.runs.truncate(checkpoint.runs);
            self.relationships.truncate(checkpoint.relationships);
        }
        self.descriptions.clear();
        result
    }

    fn add_documents(
        &mut self,
        artifact_label: &str,
        encoding: ScipEncoding,
        payload: &[u8],
        budgets: ScipResourceBudgets,
    ) -> ScipIngestResult<ScipIngestSummary> {
        if budgets.max_elapsed_ms == 0 {
            return Err(resource_budget_exceeded(
                artifact_label,
                ScipResourceBudgetCode::ElapsedMs,
                "scip ingest elapsed time budget is zero",
                0,
                0,
            ));
        }
        enforce_limit(
            artifact_label,
            ScipResourceBudgetCode::PayloadBytes,
            "scip payload bytes exceed configured budget",
            budgets.max_payload_bytes,
            payload.len(),
        )?;
        let enforce_document_limit = |count| {
            enforce_limit(
                artifact_label,
                ScipResourceBudgetCode::Documents,
                "scip document count exceeds configured budget",
                budgets.max_documents,
                count,
            )
        };

        let started_at = Instant::now();
        let mut summary = ScipIngestSummary {
            artifact_label: artifact_label.to_owned(),
            documents_ingested: 0,
            symbols_upserted: 0,
            occurrences_upserted: 0,
            relationships_upserted: 0,
        };
        match encoding {
            ScipEncoding::Json => {
                let index = serde_json::from_slice::<ScipIndexJson<'_>>(payload)
                    .map_err(|error| json_error(artifact_label, &error))?;
                enforce_document_limit(index.documents.len())?;
                for document in index.documents {
                    enforce_elapsed_budget(artifact_label, started_at, budgets)?;
                    self.add_document(
                        &document.relative_path,
                        document.occurrences.into_iter().map(Ok),
                        document.symbols.into_iter().map(Ok),
                        &mut summary,
                    )?;
                }
            }
            ScipEncoding::Protobuf => {
                let wire_error = |error| wire_error(artifact_label, error);
                // Counting only steps over the documents, so do it before any work.
                let mut count = 0;
                for document in ScipIndexReader::new(payload) {
                    document.map_err(wire_error)?;
                    count += 1;
                }
                enforce_document_limit(count)?;
                for document in ScipIndexReader::new(payload) {
                    enforce_elapsed_budget(artifact_label, started_at, budgets)?;
                    let document = document.map_err(wire_error)?;
                    self.add_document(
                        document.relative_path().map_err(wire_error)?,
                        document.occurrences(),
                        document.symbols(),
                        &mut summary,
                    )?;
                }
            }
        }
        enforce_elapsed_budget(artifact_label, started_at, budgets)?;
        Ok(summary)
    }

    fn add_document<'a>(
        &mut self,
        relative_path: &str,
        occurrence_records: impl Iterator<Item = Result<ScipOccurrenceRecord<'a>, WireError>>,
        symbol_records: impl Iterator<Item = Result<ScipSymbolRecord<'a>, WireError>>,
        summary: &mut ScipIngestSummary,
    ) -> ScipIngestResult<()> {
        let artifact_label = summary.artifact_label.as_str();
        let table_full = |TableFull| store_full(artifact_label);
        let path = document_path(artifact_label, relative_path)?;
        let path_id = self.paths.intern(&path).map_err(table_full)?;

        let mut occurrences = Vec::new();
        for record in occurrence_records {
            let record = record.map_err(|error| wire_error(artifact_label, error))?;
            let (symbol, range, roles) = checked_occurrence(artifact_label, &path, &record)?;
            let [start_line, start_column, end_line, end_column] = range;
            occurrences.push(StoredOccurrence {
                start_line,
                start_column,
                end_line,
                end_column,
                symbol: self.symbols.intern(symbol).map_err(table_full)?,
                roles,
            });
        }
        occurrences.sort_unstable();
        occurrences.dedup();
        summary.occurrences_upserted += occurrences.len();
        keep_last_of_each_site(&mut occurrences);
        self.occurrences.append(&mut occurrences);
        self.runs.push(OccurrenceRun {
            path: path_id,
            end: u32::try_from(self.occurrences.len()).map_err(|_| store_full(artifact_label))?,
        });

        let first_description = self.descriptions.len();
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
            let symbol_id = self.symbols.intern(symbol).map_err(table_full)?;
            let kind = symbol_kind(record.kind.as_ref());
            let labels = SymbolLabels {
                display_name: self
                    .labels
                    .intern(record.display_name.trim())
                    .map_err(table_full)?,
                kind: self.labels.intern(&kind).map_err(table_full)?,
            };
            self.descriptions.push(SymbolDescription {
                path: path_id,
                symbol: symbol_id,
                labels,
            });
            for relationship in &record.relationships {
                let (target, kinds) =
                    checked_relationship(artifact_label, &path, symbol, relationship)?;
                let to = self.symbols.intern(target).map_err(table_full)?;
                relationships.extend(kinds.map(|kind| StoredRelationship {
                    from: symbol_id,
                    to,
                    kind,
                }));
            }
        }
        relationships.sort_unstable();
        relationships.dedup();
        summary.relationships_upserted += relationships.len();
        self.relationships.append(&mut relationships);
        u32::try_from(self.relationships.len()).map_err(|_| store_full(artifact_label))?;

        // Of several descriptions in one document, the greatest is applied last and wins.
        let labels = &self.labels;
        let key = |item: &SymbolDescription| {
            (
                item.symbol,
                labels.get(item.labels.display_name),
                labels.get(item.labels.kind),
            )
        };
        self.descriptions[first_description..]
            .sort_unstable_by(|left, right| key(left).cmp(&key(right)));
        summary.symbols_upserted += self.descriptions[first_description..]
            .chunk_by(|left, right| left.symbol == right.symbol && left.labels == right.labels)
            .count();
        summary.documents_ingested += 1;
        Ok(())
    }

    /// Applies the symbol information of a complete artifact in path order; the last write wins.
    fn apply_descriptions(&mut self) {
        let paths = &self.paths;
        self.descriptions.sort_by(|left, right| {
            if left.path == right.path {
                std::cmp::Ordering::Equal
            } else {
                paths.get(left.path).cmp(paths.get(right.path))
            }
        });
        self.symbol_labels.resize(self.symbols.len(), None);
        for description in &self.descriptions {
            self.symbol_labels[description.symbol as usize] = Some(description.labels);
            if is_local_symbol(self.symbols.get(description.symbol)) {
                self.local_descriptions.push(*description);
            }
        }
    }

    /// Sorts what was added and makes it visible in the graph.
    pub fn finish(self) {
        let (paths, path_ranks) = self.paths.into_sorted_table();
        let (symbols, symbol_ranks) = self.symbols.into_sorted_table();

        let mut symbol_labels = vec![None; symbols.len()];
        for (rank, labels) in symbol_ranks.iter().zip(self.symbol_labels) {
            symbol_labels[*rank as usize] = labels;
        }

        let mut local_descriptions = self.local_descriptions;
        for description in &mut local_descriptions {
            description.path = path_ranks[description.path as usize];
            description.symbol = symbol_ranks[description.symbol as usize];
        }
        // The sort is stable and the last description of a symbol wins, as in `symbol_labels`.
        local_descriptions.sort_by_key(|item| (item.path, item.symbol));
        local_descriptions.dedup_by(|later, kept| {
            let same = (later.path, later.symbol) == (kept.path, kept.symbol);
            if same {
                *kept = *later;
            }
            same
        });
        local_descriptions.shrink_to_fit();

        let mut start = 0;
        let mut runs = Vec::with_capacity(self.runs.len());
        for run in &self.runs {
            runs.push((path_ranks[run.path as usize], start..run.end as usize));
            start = run.end as usize;
        }
        // The sort is stable, so runs of the same path stay in the order they were added.
        runs.sort_by_key(|(path, _)| *path);
        let mut occurrences = Vec::with_capacity(self.occurrences.len());
        let mut path_ends = Vec::with_capacity(paths.len());
        let mut in_file = Vec::new();
        for file in runs.chunk_by(|left, right| left.0 == right.0) {
            for (_, run) in file {
                in_file.extend(self.occurrences[run.clone()].iter().map(|occurrence| {
                    StoredOccurrence {
                        symbol: symbol_ranks[occurrence.symbol as usize],
                        ..*occurrence
                    }
                }));
            }
            in_file.sort_by_key(|occurrence| StoredOccurrence {
                roles: 0,
                ..*occurrence
            });
            keep_last_of_each_site(&mut in_file);
            occurrences.append(&mut in_file);
            path_ends.push(occurrences.len() as u32);
        }
        occurrences.shrink_to_fit();

        let mut relationships = self.relationships;
        for relationship in &mut relationships {
            relationship.from = symbol_ranks[relationship.from as usize];
            relationship.to = symbol_ranks[relationship.to as usize];
        }
        relationships.sort_unstable();
        relationships.dedup();
        relationships.shrink_to_fit();

        *self.target = PreciseRepository {
            paths,
            symbols,
            labels: self.labels.into_table(),
            symbol_labels,
            local_descriptions,
            occurrences,
            occurrences_by_path: Partition::from_ends(path_ends),
            relationships,
            ..PreciseRepository::default()
        };
        self.target.rebuild_indexes();
    }
}

/// Drops all but the last of neighbors that differ only in their roles.
fn keep_last_of_each_site(occurrences: &mut Vec<StoredOccurrence>) {
    occurrences.dedup_by(|later, kept| {
        let same = later.is_same_site(kept);
        if same {
            *kept = *later;
        }
        same
    });
}

fn document_path(artifact_label: &str, relative_path: &str) -> ScipIngestResult<String> {
    let raw_path = relative_path.trim();
    if raw_path.is_empty() {
        return Err(invalid_input(
            artifact_label,
            ScipInvalidInputCode::MissingDocumentPath,
            "document.relative_path must not be empty",
        ));
    }
    normalize_scip_document_relative_path(raw_path).ok_or_else(|| {
        invalid_input(
            artifact_label,
            ScipInvalidInputCode::InvalidDocumentPath,
            format!(
                "document.relative_path '{raw_path}' must be a repository-relative path \
                 without absolute roots or parent-directory escapes"
            ),
        )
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

fn symbol_kind(kind: Option<&ScipKindRecord<'_>>) -> Cow<'static, str> {
    match kind {
        Some(ScipKindRecord::Number(value)) => i32::try_from(*value)
            .ok()
            .and_then(ScipSymbolKind::from_number)
            .map_or_else(|| format!("kind_{value}").into(), |kind| kind.name().into()),
        Some(ScipKindRecord::Text(value)) if !value.trim().is_empty() => {
            normalize_scip_kind_name(value.trim()).into()
        }
        _ => "unknown".into(),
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

/// Checks an occurrence and returns its symbol, zero-based range, and roles.
fn checked_occurrence<'r>(
    artifact_label: &str,
    path: &str,
    occurrence: &'r ScipOccurrenceRecord<'_>,
) -> ScipIngestResult<(&'r str, [u32; 4], u32)> {
    let symbol = occurrence.symbol.trim();
    let roles = u32::try_from(occurrence.symbol_roles).map_err(|_| {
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
    let range = checked_range(artifact_label, path, symbol, &occurrence.range)?;
    Ok((symbol, range, roles))
}

/// Checks a range and returns start line, start column, end line, and end column.
fn checked_range(
    artifact_label: &str,
    path: &str,
    symbol: &str,
    range: &ScipRangeRecord,
) -> ScipIngestResult<[u32; 4]> {
    let invalid_range = |problem: &str| {
        invalid_input(
            artifact_label,
            ScipInvalidInputCode::InvalidRange,
            format!("occurrence range for symbol '{symbol}' in '{path}' {problem}"),
        )
    };
    let values = match range.values() {
        Some(&[line, start_column, end_column]) => [line, start_column, line, end_column],
        Some(&[start_line, start_column, end_line, end_column]) => {
            [start_line, start_column, end_line, end_column]
        }
        _ => return Err(invalid_range("must have 3 or 4 numbers")),
    };
    let mut checked = [0; 4];
    for (checked, value) in checked.iter_mut().zip(values) {
        *checked = u32::try_from(value).map_err(|_| invalid_range("must not be negative"))?;
    }
    let [start_line, start_column, end_line, end_column] = checked;
    if (end_line, end_column) < (start_line, start_column) {
        return Err(invalid_range("has end before start"));
    }
    Ok(checked)
}

/// Checks a relationship and returns its target and one kind per flag that it sets.
fn checked_relationship<'r>(
    artifact_label: &str,
    path: &str,
    source_symbol: &str,
    relationship: &'r ScipRelationshipRecord<'_>,
) -> ScipIngestResult<(
    &'r str,
    impl Iterator<Item = PreciseRelationshipKind> + use<>,
)> {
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
    let kinds = kinds
        .into_iter()
        .filter_map(|(is_set, kind)| is_set.then_some(kind));
    Ok((target_symbol, kinds))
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

/// The store numbers strings and records with 32 bits.
fn store_full(artifact_label: &str) -> ScipIngestError {
    resource_budget_exceeded(
        artifact_label,
        ScipResourceBudgetCode::PayloadBytes,
        "precise graph cannot hold more scip data",
        u64::from(u32::MAX),
        u64::from(u32::MAX) + 1,
    )
}

fn enforce_limit(
    artifact_label: &str,
    code: ScipResourceBudgetCode,
    message: &str,
    limit: usize,
    actual: usize,
) -> ScipIngestResult<()> {
    if actual <= limit {
        return Ok(());
    }
    Err(resource_budget_exceeded(
        artifact_label,
        code,
        message,
        u64::try_from(limit).unwrap_or(u64::MAX),
        u64::try_from(actual).unwrap_or(u64::MAX),
    ))
}

/// Builds a structured SCIP invalid-input error without source coordinates.
fn invalid_input(
    artifact_label: &str,
    code: ScipInvalidInputCode,
    message: impl Into<String>,
) -> ScipIngestError {
    ScipIngestError::InvalidInput {
        diagnostic: ScipInvalidInputDiagnostic {
            artifact_label: artifact_label.to_owned(),
            code,
            message: message.into(),
            line: None,
            column: None,
        },
    }
}

/// Builds a structured SCIP resource-budget exceeded error with limit/actual values.
fn resource_budget_exceeded(
    artifact_label: &str,
    code: ScipResourceBudgetCode,
    message: impl Into<String>,
    limit: u64,
    actual: u64,
) -> ScipIngestError {
    ScipIngestError::ResourceBudgetExceeded {
        diagnostic: ScipResourceBudgetDiagnostic {
            artifact_label: artifact_label.to_owned(),
            code,
            message: message.into(),
            limit,
            actual,
        },
    }
}

/// Fails when an artifact takes longer than the configured budget.
fn enforce_elapsed_budget(
    artifact_label: &str,
    started_at: Instant,
    budgets: ScipResourceBudgets,
) -> ScipIngestResult<()> {
    if budgets.max_elapsed_ms == u64::MAX {
        return Ok(());
    }

    let elapsed_ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
    if elapsed_ms > budgets.max_elapsed_ms {
        return Err(resource_budget_exceeded(
            artifact_label,
            ScipResourceBudgetCode::ElapsedMs,
            "scip ingest elapsed time exceeded",
            budgets.max_elapsed_ms,
            elapsed_ms,
        ));
    }

    Ok(())
}
