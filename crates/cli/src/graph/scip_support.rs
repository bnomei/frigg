//! Validates SCIP records and merges them into the precise graph in input order.
//! The CLI batches protobuf documents for parallel decoding with `frigg-scip-codec`.
//! JSON ingest reads the whole artifact.

use std::borrow::Cow;
use std::io::{self, Read, Seek, SeekFrom};
use std::time::Instant;

use rayon::prelude::*;
use serde::Deserialize;

use super::precise_store::{
    PackedOccurrence, Partition, PreciseRepository, StoredOccurrence, StoredRelationship,
    SymbolLabels, WidePlace,
};
use super::scip::reader::{
    ColumnUnit, ScipDocumentReader, ScipIndexReader, ScipKindRecord, ScipOccurrenceRecord,
    ScipRangeRecord, ScipReadError, ScipRelationshipRecord, ScipSymbolRecord,
};
use super::scip::{ScipSymbolKind, WireError};
use super::string_table::{Interner, TableFull};
use super::symbol_table::{DocumentSymbols, SymbolInterner};
use super::*;
use crate::languages::ReadText;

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

/// Checks document paths for a match. Protobuf input is read one document at a time.
pub(crate) fn scip_index_covers(
    encoding: ScipEncoding,
    mut payload: impl Read + Seek,
    is_meant: impl Fn(&str) -> bool,
) -> Result<bool, ScipReadError> {
    let mut bytes = Vec::new();
    if encoding == ScipEncoding::Json {
        payload.read_to_end(&mut bytes)?;
        let index = serde_json::from_slice::<ScipIndexJson<'_>>(&bytes).map_err(io::Error::from)?;
        let mut paths = index.documents.iter().map(|item| &item.relative_path);
        return Ok(paths.any(|path| is_meant(path)));
    }
    let size = payload.seek(SeekFrom::End(0))?;
    let mut index = ScipIndexReader::new(payload, usize::try_from(size).unwrap_or(usize::MAX));
    let (_, documents) = index.find_documents(usize::MAX)?;
    for document in documents {
        let start = document.start;
        index.read(document, &mut bytes)?;
        let (path, _) = ScipDocumentReader::new(&bytes, start).path_and_column_unit()?;
        if is_meant(path) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Merges SCIP artifacts with a repository's existing precise graph.
///
/// Adding a document preserves earlier relationships and occurrences in that file.
/// Later artifacts replace labels by symbol and roles by symbol, path and range.
///
/// Call [`ScipOverlay::finish`] even after a failed [`ScipOverlay::add`]. Dropping the
/// overlay without finishing discards the original data as well as accepted additions.
#[must_use = "the repository has no precise data until `finish` is called"]
pub struct ScipOverlay<'g> {
    /// Scope local symbol IDs to their defining file. See [`local_symbol_file`].
    pub(crate) separates_local_symbols: bool,
    /// Built-in resolver name, absent for external artifacts.
    pub(crate) resolver: Option<&'static str>,
    /// Supplies source text for column conversion. Without it, offsets are treated as bytes.
    pub(crate) read_source: Option<ReadText<'g>>,
    target: &'g mut PreciseRepository,
    paths: Interner,
    symbols: SymbolInterner,
    labels: Interner,
    symbol_labels: Vec<Option<SymbolLabels>>,
    /// Grouped into `runs`, and sorted and distinct within a run.
    occurrences: Vec<PackedOccurrence>,
    wide: Vec<WidePlace>,
    runs: Vec<OccurrenceRun>,
    relationships: Vec<StoredRelationship>,
    /// Symbol information of the artifact being added, in document order.
    descriptions: Vec<SymbolDescription>,
}

/// The previous run's exclusive end is this document's start in the occurrence array.
struct OccurrenceRun {
    path: u32,
    end: u32,
}

struct SymbolDescription {
    path: u32,
    symbol: u32,
    labels: SymbolLabels,
}

/// Target protobuf batch sizes. The lower test threshold exercises multi-batch ingest.
const MIN_PIECE_BYTES: usize = if cfg!(test) { 256 } else { 1024 * 1024 };
const MAX_PIECE_BYTES: usize = 8 * 1024 * 1024;

/// Document-local symbol and label IDs allow parallel validation without shared interners.
struct DecodedDocument {
    path: String,
    symbols: DocumentSymbols,
    labels: Interner,
    /// Sorted, with one occurrence per site.
    occurrences: Vec<StoredOccurrence>,
    /// Sorted and distinct.
    relationships: Vec<StoredRelationship>,
    descriptions: Vec<(u32, SymbolLabels)>,
    occurrences_upserted: usize,
    symbols_upserted: usize,
}

/// Collection lengths for rolling back a failed artifact.
struct Checkpoint {
    paths: usize,
    symbols: (usize, usize),
    labels: usize,
    occurrences: usize,
    wide: usize,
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
            separates_local_symbols: true,
            resolver: None,
            read_source: None,
            target,
            paths: Interner::new(stored.paths),
            symbols: SymbolInterner::new(stored.symbols),
            labels: Interner::new(stored.labels),
            symbol_labels: stored.symbol_labels,
            occurrences: stored.occurrences,
            wide: stored.wide,
            runs,
            relationships: stored.relationships,
            descriptions: Vec::new(),
        }
    }

    /// Merges one artifact or rolls back its changes on error. Time checks run between
    /// document merges and at the end, not during decoding.
    pub fn add(
        &mut self,
        artifact_label: &str,
        encoding: ScipEncoding,
        payload: impl Read + Seek,
        budgets: ScipResourceBudgets,
    ) -> ScipIngestResult<ScipIngestSummary> {
        let checkpoint = Checkpoint {
            paths: self.paths.len(),
            symbols: self.symbols.checkpoint(),
            labels: self.labels.len(),
            occurrences: self.occurrences.len(),
            wide: self.wide.len(),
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
            self.wide.truncate(checkpoint.wide);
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
        mut payload: impl Read + Seek,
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
        let io_error = |error| read_failed(artifact_label, &error);
        let size = payload.seek(SeekFrom::End(0)).map_err(io_error)?;
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        enforce_limit(
            artifact_label,
            ScipResourceBudgetCode::PayloadBytes,
            "scip payload bytes exceed configured budget",
            budgets.max_payload_bytes,
            size,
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
                let mut bytes = Vec::new();
                payload.rewind().map_err(io_error)?;
                payload
                    .take(size as u64)
                    .read_to_end(&mut bytes)
                    .map_err(io_error)?;
                let index = serde_json::from_slice::<ScipIndexJson<'_>>(&bytes)
                    .map_err(|error| json_error(artifact_label, &error))?;
                enforce_document_limit(index.documents.len())?;
                for document in index.documents {
                    enforce_elapsed_budget(artifact_label, started_at, budgets)?;
                    let document = DecodedDocument::new(
                        artifact_label,
                        self.separates_local_symbols,
                        None,
                        &document.relative_path,
                        document.occurrences.into_iter().map(Ok),
                        document.symbols.into_iter().map(Ok),
                    )?;
                    self.add_document(document, &mut summary)?;
                }
            }
            ScipEncoding::Protobuf => {
                let mut index = ScipIndexReader::new(payload, size);
                let (count, documents) =
                    index
                        .find_documents(budgets.max_documents)
                        .map_err(|error| match error {
                            ScipReadError::Io(error) => read_failed(artifact_label, &error),
                            ScipReadError::Wire(error) => wire_error(artifact_label, error),
                        })?;
                enforce_document_limit(count)?;
                let separates_local_symbols = self.separates_local_symbols;
                let resolver = self.resolver;
                let read_source = self.read_source;
                // Raw bytes and decoded documents coexist until the batch merges.
                let piece_bytes = (size / 4).clamp(MIN_PIECE_BYTES, MAX_PIECE_BYTES);
                let mut bytes = Vec::new();
                let mut rest = documents.as_slice();
                while let Some(first) = rest.first() {
                    let start = first.start;
                    let fitting = rest.partition_point(|item| item.end - start <= piece_bytes);
                    // A document larger than the target occupies a batch by itself.
                    let (piece, later) = rest.split_at(fitting.max(1));
                    rest = later;
                    let end = piece.last().map_or(start, |last| last.end);
                    index.read(start..end, &mut bytes).map_err(io_error)?;
                    let decoded = piece
                        .par_iter()
                        .map(|item| {
                            let body = &bytes[item.start - start..item.end - start];
                            let document = ScipDocumentReader::new(body, item.start);
                            let (path, column_unit) = document
                                .path_and_column_unit()
                                .map_err(|error| wire_error(artifact_label, error))?;
                            let mut decoded = DecodedDocument::new(
                                artifact_label,
                                separates_local_symbols,
                                resolver,
                                path,
                                document.occurrences(),
                                document.symbols(),
                            )?;
                            if column_unit != ColumnUnit::Byte
                                && let Some(source) =
                                    read_source.and_then(|read| read(&decoded.path))
                            {
                                decoded.count_columns_in_bytes(&source, column_unit);
                            }
                            Ok(decoded)
                        })
                        .collect::<Vec<_>>();
                    for document in decoded {
                        enforce_elapsed_budget(artifact_label, started_at, budgets)?;
                        self.add_document(document?, &mut summary)?;
                    }
                }
            }
        }
        enforce_elapsed_budget(artifact_label, started_at, budgets)?;
        Ok(summary)
    }

    /// Remaps document-local IDs to overlay IDs.
    fn add_document(
        &mut self,
        document: DecodedDocument,
        summary: &mut ScipIngestSummary,
    ) -> ScipIngestResult<()> {
        let full = || store_full(&summary.artifact_label);
        let table_full = |TableFull| full();
        let path = self.paths.intern(&document.path).map_err(table_full)?;
        let symbols = self
            .symbols
            .intern_all(&document.symbols)
            .map_err(table_full)?;
        let labels = self
            .labels
            .intern_all(&document.labels)
            .map_err(table_full)?;

        self.occurrences.reserve(document.occurrences.len());
        for mut occurrence in document.occurrences {
            occurrence.symbol = symbols[occurrence.symbol as usize];
            self.occurrences
                .push(PackedOccurrence::pack(occurrence, &mut self.wide).map_err(table_full)?);
        }
        let end = u32::try_from(self.occurrences.len()).map_err(|_| full())?;
        self.runs.push(OccurrenceRun { path, end });

        self.relationships.extend(
            document
                .relationships
                .iter()
                .map(|item| StoredRelationship {
                    from: symbols[item.from as usize],
                    to: symbols[item.to as usize],
                    kind: item.kind,
                }),
        );
        u32::try_from(self.relationships.len()).map_err(|_| full())?;

        self.descriptions
            .extend(
                document
                    .descriptions
                    .iter()
                    .map(|(symbol, item)| SymbolDescription {
                        path,
                        symbol: symbols[*symbol as usize],
                        labels: SymbolLabels {
                            display_name: labels[item.display_name as usize],
                            kind: labels[item.kind as usize],
                        },
                    }),
            );

        summary.documents_ingested += 1;
        summary.occurrences_upserted += document.occurrences_upserted;
        summary.relationships_upserted += document.relationships.len();
        summary.symbols_upserted += document.symbols_upserted;
        Ok(())
    }

    /// Within an artifact, labels from the lexicographically last document path win.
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
        }
    }

    /// Publishes the merged repository and rebuilds its lookup indexes.
    pub fn finish(self) {
        drop(self.descriptions);
        let (paths, path_ranks) = self.paths.into_sorted_table();
        let (symbols, symbol_ranks) = self.symbols.into_sorted_table();

        let mut symbol_labels = vec![None; symbols.len()];
        for (rank, labels) in symbol_ranks.iter().zip(self.symbol_labels) {
            symbol_labels[*rank as usize] = labels;
        }

        let mut start = 0;
        let mut runs = Vec::with_capacity(self.runs.len());
        for run in &self.runs {
            runs.push((path_ranks[run.path as usize], start..run.end as usize));
            start = run.end as usize;
        }
        // Path-ordered input avoids a second occurrence array.
        let mut occurrences = self.occurrences;
        if !runs.is_sorted_by_key(|(path, _)| *path) {
            // Stable, so runs of the same path stay in the order they were added.
            runs.sort_by_key(|(path, _)| *path);
            let mut sorted = Vec::with_capacity(occurrences.len());
            for (_, run) in &runs {
                sorted.extend_from_slice(&occurrences[run.clone()]);
            }
            occurrences = sorted;
        }
        for occurrence in &mut occurrences {
            occurrence.symbol = symbol_ranks[occurrence.symbol as usize];
        }
        let mut path_ends = Vec::with_capacity(paths.len());
        let mut start = 0;
        let mut kept = 0;
        for file in runs.chunk_by(|left, right| left.0 == right.0) {
            let end = start + file.iter().map(|(_, run)| run.len()).sum::<usize>();
            // Only ties on range can have changed order within a run. Across runs, the last
            // occurrence of each site wins, even when it has fewer roles.
            occurrences[start..end].sort_by_key(|item| StoredOccurrence {
                roles: 0,
                ..item.unpack(&self.wide)
            });
            if file.len() == 1 {
                occurrences.copy_within(start..end, kept);
                kept += end - start;
            } else {
                for at in start..end {
                    let item = occurrences[at];
                    if at + 1 == end
                        || !item
                            .unpack(&self.wide)
                            .is_same_site(&occurrences[at + 1].unpack(&self.wide))
                    {
                        occurrences[kept] = item;
                        kept += 1;
                    }
                }
            }
            path_ends.push(kept as u32);
            start = end;
        }
        occurrences.truncate(kept);
        occurrences.shrink_to_fit();

        let mut relationships = self.relationships;
        for relationship in &mut relationships {
            relationship.from = symbol_ranks[relationship.from as usize];
            relationship.to = symbol_ranks[relationship.to as usize];
        }
        relationships.sort_unstable();
        relationships.dedup();
        relationships.shrink_to_fit();
        drop(symbol_ranks);

        *self.target = PreciseRepository {
            paths,
            symbols,
            labels: self.labels.into_table(),
            symbol_labels,
            occurrences,
            wide: self.wide,
            occurrences_by_path: Partition::from_ends(path_ends),
            relationships,
            ..PreciseRepository::default()
        };
        self.target.rebuild_indexes();
    }
}

impl DecodedDocument {
    /// Converts to byte offsets without clamping columns beyond the line to its end.
    fn count_columns_in_bytes(&mut self, source: &str, unit: ColumnUnit) {
        if source.is_ascii() {
            return;
        }
        // Record only columns where the cumulative byte adjustment changes.
        let lines = source.split('\n').map(|line| {
            let (mut column, mut more) = (0, 0);
            let mut steps = Vec::new();
            for character in line.chars() {
                let units = match unit {
                    ColumnUnit::Byte => character.len_utf8(),
                    ColumnUnit::Utf16 => character.len_utf16(),
                    ColumnUnit::Char => 1,
                } as u32;
                column += units;
                if character.len_utf8() as u32 > units {
                    more += character.len_utf8() as u32 - units;
                    steps.push((column, more));
                }
            }
            steps
        });
        let lines = lines.collect::<Vec<_>>();
        let in_bytes = |line: u32, column: u32| {
            let steps = lines.get(line as usize).map_or(&[][..], Vec::as_slice);
            let before = steps.partition_point(|(end, _)| *end <= column);
            let more = before.checked_sub(1).map_or(0, |last| steps[last].1);
            column.saturating_add(more)
        };
        for occurrence in &mut self.occurrences {
            occurrence.start_column = in_bytes(occurrence.start_line, occurrence.start_column);
            occurrence.end_column = in_bytes(occurrence.end_line, occurrence.end_column);
        }
    }

    fn new<'a>(
        artifact_label: &str,
        separates_local_symbols: bool,
        resolver: Option<&str>,
        relative_path: &str,
        occurrence_records: impl Iterator<Item = Result<ScipOccurrenceRecord<'a>, WireError>>,
        symbol_records: impl Iterator<Item = Result<ScipSymbolRecord<'a>, WireError>>,
    ) -> ScipIngestResult<Self> {
        let table_full = |TableFull| store_full(artifact_label);
        let path = document_path(artifact_label, relative_path)?;
        let mut symbols = Interner::default();
        let mut labels = Interner::default();
        let mut local_name = format!("local {path}:");
        let prefix_length = local_name.len();
        let mut intern_symbol = |symbol: &str| {
            if separates_local_symbols && is_local_symbol(symbol) {
                local_name.truncate(prefix_length);
                local_name.push_str(symbol);
                symbols.intern(&local_name).map_err(table_full)
            } else {
                symbols.intern(symbol).map_err(table_full)
            }
        };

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
                symbol: intern_symbol(symbol)?,
                roles,
            });
        }
        occurrences.sort_unstable();
        occurrences.dedup();
        let occurrences_upserted = occurrences.len();
        keep_last_of_each_site(&mut occurrences);

        let mut descriptions = Vec::new();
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
            let from = intern_symbol(symbol)?;
            let display_name = labels
                .intern(record.display_name.trim())
                .map_err(table_full)?;
            let mut kind = symbol_kind(record.kind.as_ref());
            // Only Frigg's Go resolver reserves the unspecified local kind for jump labels.
            if resolver == Some("go")
                && kind == ScipSymbolKind::Unspecified.name()
                && is_local_symbol(symbol)
            {
                kind = "label".into();
            }
            let kind = labels.intern(&kind).map_err(table_full)?;
            descriptions.push((from, SymbolLabels { display_name, kind }));
            for relationship in &record.relationships {
                let (target, kinds) =
                    checked_relationship(artifact_label, &path, symbol, relationship)?;
                let to = intern_symbol(target)?;
                relationships.extend(kinds.map(|kind| StoredRelationship { from, to, kind }));
            }
        }
        relationships.sort_unstable();
        relationships.dedup();

        // Within a document the lexicographically last (display name, kind) wins per symbol.
        descriptions.sort_unstable_by_key(|(symbol, item)| {
            (
                *symbol,
                labels.get(item.display_name),
                labels.get(item.kind),
            )
        });
        descriptions.dedup();
        Ok(Self {
            path,
            symbols_upserted: descriptions.len(),
            symbols: DocumentSymbols::new(symbols).map_err(table_full)?,
            labels,
            occurrences,
            relationships,
            descriptions,
            occurrences_upserted,
        })
    }
}

/// Adjacent duplicates replace rather than combine role flags.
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

/// Expands single-line ranges to two zero-based (line, column) pairs.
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

fn read_failed(artifact_label: &str, error: &io::Error) -> ScipIngestError {
    ScipIngestError::ReadFailed {
        artifact_label: artifact_label.to_owned(),
        message: error.to_string(),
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
