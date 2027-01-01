//! Ranks possible references from identifier tokens and graph relations without requiring SCIP.

use std::time::Instant;

use super::*;

/// Accumulates heuristic references for one target symbol from graph hints and lexical scans.
pub struct HeuristicReferenceResolver<'a> {
    repository_id: &'a str,
    target_symbol: &'a SymbolDefinition,
    relation_hint_by_source: HashMap<StableSymbolId, (HeuristicReferenceConfidence, String)>,
    symbols_by_path: HashMap<&'a Path, Vec<&'a SymbolDefinition>>,
    by_location: BTreeMap<(PathBuf, usize, usize), HeuristicReference>,
    blood_target: Option<BloodReferenceTarget<'a>>,
    goose_references: Option<GooseReferences<'a>>,
    deadline: Option<Instant>,
}

/// Blood namespace and alias constraints for resolving a written name.
struct BloodReferenceTarget<'a> {
    full_name: String,
    namespaces: HashSet<&'a str>,
    /// Type aliases, which may name the target's owner. `None` stands for every type, because any
    /// type can implement a trait or service.
    stand_ins: Option<HashSet<&'a str>>,
}

impl<'a> HeuristicReferenceResolver<'a> {
    /// The target need not be in `symbols`, which may omit fields and variables.
    pub fn new(
        repository_id: &'a str,
        target_symbol: &'a SymbolDefinition,
        symbols: &'a [SymbolDefinition],
        graph: &SymbolGraph,
    ) -> Self {
        let relation_hints =
            graph.heuristic_relation_hints_for_target(&target_symbol.stable_id.to_string());
        let relation_hint_by_source = relation_hints
            .iter()
            .filter_map(|hint| {
                Some((
                    StableSymbolId::parse(&hint.source_symbol.symbol_id)?,
                    (
                        HeuristicReferenceConfidence::from(hint.confidence),
                        hint.relation.as_str().to_owned(),
                    ),
                ))
            })
            .collect::<HashMap<_, _>>();
        let mut by_location = BTreeMap::new();
        for hint in relation_hints {
            let path = PathBuf::from(&hint.source_symbol.path);
            if path == *target_symbol.path && hint.source_symbol.line == target_symbol.line {
                continue;
            }
            upsert_heuristic_reference(
                &mut by_location,
                HeuristicReference {
                    repository_id: repository_id.to_owned(),
                    symbol_id: target_symbol.stable_id.to_string(),
                    symbol_name: target_symbol.name.clone(),
                    path,
                    line: hint.source_symbol.line,
                    column: 1,
                    confidence: HeuristicReferenceConfidence::from(hint.confidence),
                    heuristic: true,
                    evidence: HeuristicReferenceEvidence::GraphRelation {
                        source_symbol_id: hint.source_symbol.symbol_id,
                        relation: hint.relation.as_str().to_owned(),
                    },
                },
            );
        }

        let mut symbols_by_path: HashMap<&'a Path, Vec<&'a SymbolDefinition>> = HashMap::new();
        for symbol in symbols {
            symbols_by_path
                .entry(&symbol.path)
                .or_default()
                .push(symbol);
        }

        Self {
            repository_id,
            target_symbol,
            relation_hint_by_source,
            symbols_by_path,
            by_location,
            blood_target: None,
            goose_references: None,
            deadline: None,
        }
    }

    /// A deadline can leave a partially scanned file without reporting an error.
    pub(crate) fn stop_at(mut self, deadline: Instant) -> Self {
        self.deadline = Some(deadline);
        self
    }

    /// Keeps only mentions in Blood files whose written path can resolve to `full_name`.
    pub(crate) fn for_blood_name(mut self, full_name: String) -> Self {
        let names_of = |is_wanted: &dyn Fn(&SymbolDefinition) -> bool| {
            self.symbols_by_path
                .values()
                .flatten()
                .filter(|symbol| symbol.language == SymbolLanguage::Blood && is_wanted(symbol))
                .map(|symbol| symbol.name.as_str())
                .collect::<HashSet<_>>()
        };
        let namespaces = names_of(&|symbol| symbol.kind == SymbolKind::Module);
        let abstract_owners =
            names_of(&|symbol| matches!(symbol.kind, SymbolKind::Trait | SymbolKind::Interface));
        let stand_ins = full_name
            .rsplit('.')
            .nth(1)
            .is_some_and(|owner| !abstract_owners.contains(owner))
            .then(|| names_of(&|symbol| symbol.kind == SymbolKind::TypeAlias));
        self.blood_target = Some(BloodReferenceTarget {
            full_name,
            namespaces,
            stand_ins,
        });
        self
    }

    pub(crate) fn for_goose_references(mut self, references: GooseReferences<'a>) -> Self {
        self.goose_references = Some(references);
        self
    }

    /// Skips the target's declaration line. A token inherits graph evidence from
    /// the innermost symbol on its line; without a hint it has low confidence.
    pub fn ingest_source(&mut self, path: &Path, source: &str) {
        let rattle = path.extension().is_some_and(|extension| extension == "rt");
        if !is_identifier_token(&self.target_symbol.name)
            || (self.blood_target.is_some() && !is_blood_path(path))
            || (self.target_symbol.language == SymbolLanguage::Rattle) != rattle
        {
            return;
        }
        let program_mentions = self
            .goose_references
            .as_ref()
            .map(|references| references.offsets_in(path, source))
            .or_else(|| {
                rattle.then(|| {
                    crate::languages::rattle_program_names(source, &self.target_symbol.name)
                })
            });

        let symbols_for_path = self
            .symbols_by_path
            .get(path)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut containing_symbol_by_line: HashMap<usize, Option<&SymbolDefinition>> =
            HashMap::new();

        for (line_index, line) in source.lines().enumerate() {
            let line_number = line_index + 1;
            let columns = token_columns(line, &self.target_symbol.name);
            if columns.is_empty() {
                continue;
            }

            for column in columns {
                if self
                    .deadline
                    .is_some_and(|deadline| Instant::now() > deadline)
                {
                    return;
                }
                if *path == *self.target_symbol.path && line_number == self.target_symbol.line {
                    continue;
                }
                if let Some(target) = &self.blood_target {
                    let namespace =
                        blood_namespace_at(symbols_for_path.iter().copied(), line_number);
                    let line_start = line.as_ptr() as usize - source.as_ptr() as usize;
                    if !blood_mention_can_mean(
                        source,
                        line_start + column - 1,
                        namespace,
                        self.target_symbol,
                        &target.full_name,
                        |path| target.namespaces.contains(path),
                        |name| {
                            target
                                .stand_ins
                                .as_ref()
                                .is_none_or(|stand_ins| stand_ins.contains(name))
                        },
                    ) {
                        continue;
                    }
                }

                if let Some(mentions) = &program_mentions {
                    let line_start = line.as_ptr() as usize - source.as_ptr() as usize;
                    if !mentions.contains(&(line_start + column - 1)) {
                        continue;
                    }
                }

                let containing_symbol = *containing_symbol_by_line
                    .entry(line_number)
                    .or_insert_with(|| {
                        find_innermost_symbol_for_line_in_file(symbols_for_path, line_number)
                    });
                let (confidence, evidence) = containing_symbol
                    .and_then(|symbol| {
                        self.relation_hint_by_source.get(&symbol.stable_id).map(
                            |(confidence, relation)| {
                                (
                                    *confidence,
                                    HeuristicReferenceEvidence::GraphRelation {
                                        source_symbol_id: symbol.stable_id.to_string(),
                                        relation: relation.clone(),
                                    },
                                )
                            },
                        )
                    })
                    .unwrap_or((
                        HeuristicReferenceConfidence::Low,
                        HeuristicReferenceEvidence::LexicalToken,
                    ));

                upsert_heuristic_reference(
                    &mut self.by_location,
                    HeuristicReference {
                        repository_id: self.repository_id.to_owned(),
                        symbol_id: self.target_symbol.stable_id.to_string(),
                        symbol_name: self.target_symbol.name.clone(),
                        path: path.to_path_buf(),
                        line: line_number,
                        column,
                        confidence,
                        heuristic: true,
                        evidence,
                    },
                );
            }
        }
    }

    /// Returns the strongest reference per location, highest confidence first.
    /// At equal confidence, graph evidence wins over a lexical match.
    pub fn finish(self) -> Vec<HeuristicReference> {
        let mut references = self.by_location.into_values().collect::<Vec<_>>();
        references.sort_by(heuristic_reference_order);
        references
    }
}

/// Returns no references when `symbol_id` is absent from the supplied corpus.
pub fn resolve_heuristic_references(
    repository_id: &str,
    symbol_id: StableSymbolId,
    symbols: &[SymbolDefinition],
    graph: &SymbolGraph,
    sources_by_path: &BTreeMap<PathBuf, String>,
) -> Vec<HeuristicReference> {
    let mut targets = symbols.iter();
    let Some(target) = targets.find(|symbol| symbol.stable_id == symbol_id) else {
        return Vec::new();
    };
    let mut resolver = HeuristicReferenceResolver::new(repository_id, target, symbols, graph);

    for (path, source) in sources_by_path {
        resolver.ingest_source(path, source);
    }

    resolver.finish()
}

fn heuristic_reference_order(
    left: &HeuristicReference,
    right: &HeuristicReference,
) -> std::cmp::Ordering {
    right
        .confidence
        .cmp(&left.confidence)
        .then(left.path.cmp(&right.path))
        .then(left.line.cmp(&right.line))
        .then(left.column.cmp(&right.column))
        .then(
            heuristic_evidence_rank(&right.evidence).cmp(&heuristic_evidence_rank(&left.evidence)),
        )
}

fn heuristic_evidence_rank(evidence: &HeuristicReferenceEvidence) -> u8 {
    match evidence {
        HeuristicReferenceEvidence::GraphRelation { .. } => 2,
        HeuristicReferenceEvidence::LexicalToken => 1,
    }
}

fn upsert_heuristic_reference(
    by_location: &mut BTreeMap<(PathBuf, usize, usize), HeuristicReference>,
    candidate: HeuristicReference,
) {
    let key = (candidate.path.clone(), candidate.line, candidate.column);
    let should_replace = match by_location.get(&key) {
        None => true,
        Some(existing) => {
            candidate.confidence > existing.confidence
                || (candidate.confidence == existing.confidence
                    && heuristic_evidence_rank(&candidate.evidence)
                        > heuristic_evidence_rank(&existing.evidence))
        }
    };

    if should_replace {
        by_location.insert(key, candidate);
    }
}

fn is_identifier_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(is_identifier_byte)
}

fn token_columns(line: &str, token: &str) -> Vec<usize> {
    if token.is_empty() || token.len() > line.len() {
        return Vec::new();
    }

    let mut columns = Vec::new();
    let mut offset = 0;
    while let Some(relative) = line[offset..].find(token) {
        let start = offset + relative;
        let end = start + token.len();
        if token_has_boundaries(line.as_bytes(), start, end) {
            columns.push(start + 1);
        }
        offset = end;
        if offset >= line.len() {
            break;
        }
    }
    columns
}

fn token_has_boundaries(line: &[u8], start: usize, end: usize) -> bool {
    let left_is_boundary = if start == 0 {
        true
    } else {
        !is_identifier_byte(line[start - 1])
    };
    let right_is_boundary = if end >= line.len() {
        true
    } else {
        !is_identifier_byte(line[end])
    };

    left_is_boundary && right_is_boundary
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn find_innermost_symbol_for_line_in_file<'a>(
    symbols_for_path: &[&'a SymbolDefinition],
    line: usize,
) -> Option<&'a SymbolDefinition> {
    symbols_for_path
        .iter()
        .copied()
        .filter(|symbol| line >= symbol.span.start_line && line <= symbol.span.end_line)
        .min_by(|left, right| {
            let left_span = left.span.end_line.saturating_sub(left.span.start_line);
            let right_span = right.span.end_line.saturating_sub(right.span.start_line);
            left_span
                .cmp(&right_span)
                .then(left.span.start_line.cmp(&right.span.start_line))
                .then(left.stable_id.cmp(&right.stable_id))
        })
}
