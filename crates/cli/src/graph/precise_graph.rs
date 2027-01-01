//! Resolves navigation targets from SCIP symbols, source positions and relationships.
//! Frigg-generated indexes distinguish unresolved names from known external references.

use super::precise_store::{StoredOccurrence, StoredRelationship};
use super::*;
use crate::languages::{SymbolLanguage, resolver_of_outside_name, resolver_of_symbol};

fn goose_candidate_kind(kind: &str) -> bool {
    matches!(kind, "function" | "field" | "enum_member")
}

impl SymbolGraph {
    fn precise_parts(&self, repository_id: &str) -> impl Iterator<Item = &PreciseRepository> {
        let parts = self.precise.get(repository_id).into_iter().flatten();
        parts.map(Arc::as_ref)
    }

    fn part_with_symbol(&self, repository_id: &str, symbol: &str) -> Option<&PreciseRepository> {
        self.precise_parts(repository_id)
            .find(|precise| precise.symbols.find(symbol).is_some())
    }

    fn part_with_file(&self, repository_id: &str, path: &str) -> Option<&PreciseRepository> {
        self.precise_parts(repository_id)
            .find(|precise| !precise.occurrences_in(path).is_empty())
    }

    /// Totals SCIP records across repositories. Only symbols with metadata count,
    /// even though occurrences and relationships can name other symbols.
    pub fn precise_counts(&self) -> PreciseGraphCounts {
        self.precise
            .values()
            .flatten()
            .fold(PreciseGraphCounts::default(), |total, precise| {
                PreciseGraphCounts {
                    symbols: total.symbols + precise.described_symbols().count(),
                    occurrences: total.occurrences + precise.occurrences.len(),
                    relationships: total.relationships + precise.relationships.len(),
                }
            })
    }

    /// Drops all precise SCIP state while leaving the heuristic graph intact.
    pub fn clear_precise_data(&mut self) {
        self.precise.clear();
    }

    /// Looks up a SCIP identifier within one repository. A file-qualified local
    /// can resolve without metadata, using its local id and the kind `unknown`.
    pub fn precise_symbol(&self, repository_id: &str, symbol: &str) -> Option<PreciseSymbolRecord> {
        let precise = self.part_with_symbol(repository_id, symbol)?;
        precise.symbol_record(repository_id, precise.symbols.find(symbol)?)
    }

    /// Symbols with metadata, ordered by SCIP identifier across all repository parts.
    pub fn precise_symbols_for_repository(&self, repository_id: &str) -> Vec<PreciseSymbolRecord> {
        let mut symbols = self
            .precise_parts(repository_id)
            .flat_map(|precise| {
                precise
                    .described_symbols()
                    .filter_map(|(symbol, _)| precise.symbol_record(repository_id, symbol))
            })
            .collect::<Vec<_>>();
        symbols.sort_by(|left, right| left.symbol.cmp(&right.symbol));
        symbols
    }

    /// All precise occurrences of a symbol (definitions and references), sorted by path/range.
    pub fn precise_occurrences_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, |_| true)
            .collect()
    }

    /// First definition-role occurrence for a symbol, if any SCIP definition site is loaded.
    pub fn precise_definition_occurrence_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Option<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, is_definition)
            .next()
    }

    /// Definition occurrences of a symbol, sorted by path/range.
    pub fn precise_definitions_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, is_definition)
            .collect()
    }

    /// Includes every role combination except those with the definition bit set.
    pub fn precise_references_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, |roles| !is_definition(roles))
            .collect()
    }

    /// Implicit dispatches count as calls but never as written uses of `__call`.
    pub(crate) fn precise_call_candidates(
        &self,
        repository_id: &str,
        target: &PreciseSymbolRecord,
    ) -> Vec<PreciseOccurrenceRecord> {
        let mut sites = self.precise_references_for_symbol(repository_id, &target.symbol);
        if target.display_name == "__call" && target.symbol.starts_with("frigg lua ") {
            let marker = format!("{}{}", target.symbol, frigg_scip::IMPLICIT_CALL_SUFFIX);
            sites
                .extend(self.occurrences_of(repository_id, &marker, |roles| !is_definition(roles)));
        }
        sites
    }

    fn occurrences_of<'g>(
        &'g self,
        repository_id: &'g str,
        symbol: &str,
        has_wanted_roles: fn(u32) -> bool,
    ) -> impl Iterator<Item = PreciseOccurrenceRecord> + use<'g> {
        let precise = self.part_with_symbol(repository_id, symbol);
        precise
            .map(|precise| {
                precise
                    .positions_of(symbol)
                    .iter()
                    .filter(move |position| has_wanted_roles(precise.occurrence(**position).roles))
                    .map(move |position| precise.occurrence_record(repository_id, *position))
            })
            .into_iter()
            .flatten()
    }

    /// Precise occurrences in one repository-relative file, sorted by range.
    pub fn precise_occurrences_for_file(
        &self,
        repository_id: &str,
        path: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        let Some(precise) = self.part_with_file(repository_id, path) else {
            return Vec::new();
        };
        precise
            .occurrences_in(path)
            .iter()
            .map(|item| precise.to_record(repository_id, path, item.unpack(&precise.wide)))
            .collect()
    }

    fn references_at<'g>(
        &'g self,
        repository_id: &str,
        path: &'g str,
        range: PreciseRange,
    ) -> impl Iterator<Item = (&'g PreciseRepository, StoredOccurrence)> + 'g {
        let start = (range.start_line, range.start_column);
        self.occurrences_in_range(repository_id, path, start..=start)
            .filter(move |(_, name)| {
                !is_definition(name.roles)
                    && name.end_line as usize + 1 == range.end_line
                    && name.end_column as usize + 1 == range.end_column
            })
    }

    /// A Goose specialization has a target-specific zero-width marker at the
    /// name's start. Look up the marker once for all uses of this target.
    pub(crate) fn possible_goose_references<'g>(
        &'g self,
        target: Option<&PreciseSymbolRecord>,
    ) -> impl Fn(&PreciseOccurrenceRecord) -> bool + use<'g> {
        let marker = target.and_then(|target| {
            if !goose_candidate_kind(&target.kind) || !target.symbol.starts_with("frigg goose ") {
                return None;
            }
            let name = frigg_scip::open_candidate_symbol("goose", &target.symbol);
            self.precise_parts(&target.repository_id)
                .find_map(|part| Some((part, part.symbols.find(&name)?)))
        });
        move |site| {
            let Some((part, symbol)) = marker else {
                return false;
            };
            let line = (site.range.start_line - 1) as u32;
            let column = (site.range.start_column - 1) as u32;
            let key = ([line, column, line, column], symbol);
            !site.is_definition()
                && part
                    .occurrences_in(&site.path)
                    .binary_search_by_key(&key, |item| {
                        let p = item.unpack(&part.wide);
                        (
                            [p.start_line, p.start_column, p.end_line, p.end_column],
                            p.symbol,
                        )
                    })
                    .is_ok()
        }
    }

    /// A single observed instantiation does not prove a generic member's owner.
    pub(crate) fn possible_goose_member_at(
        &self,
        target: &PreciseSymbolRecord,
        (path, line, column): (&str, usize, Option<usize>),
    ) -> bool {
        if !goose_candidate_kind(&target.kind) || !target.symbol.starts_with("frigg goose ") {
            return false;
        }
        let id = &target.repository_id;
        self.occurrence_at(id, path, line, column)
            .is_some_and(|(part, site)| {
                self.possible_goose_references(Some(target))(&part.to_record(id, path, site))
            })
    }

    /// Only the exact callee range can redirect the binding's outgoing edge.
    pub(crate) fn lua_dispatch_at(
        &self,
        site: &PreciseOccurrenceRecord,
    ) -> Option<PreciseSymbolRecord> {
        let id = &site.repository_id;
        let mut targets =
            self.references_at(id, &site.path, site.range)
                .filter_map(|(part, name)| {
                    let symbol = part.symbols.text(name.symbol);
                    let target = symbol.strip_suffix(frigg_scip::IMPLICIT_CALL_SUFFIX)?;
                    if !target.starts_with("frigg lua ") {
                        return None;
                    }
                    self.precise_symbol(id, target)
                        .filter(|method| method.display_name == "__call")
                });
        let target = targets.next()?;
        targets.next().is_none().then_some(target)
    }

    /// A single name can reference both a class and a constructor. Inspect every kind
    /// at the exact range without allocating records or scanning the whole file.
    pub(crate) fn precise_reference_kinds_at<'g>(
        &'g self,
        repository_id: &str,
        path: &'g str,
        range: PreciseRange,
    ) -> impl Iterator<Item = &'g str> + 'g {
        self.references_at(repository_id, path, range)
            .filter_map(|(precise, name)| {
                let labels = precise.symbol_labels[name.symbol as usize]?;
                Some(precise.labels.get(labels.kind))
            })
    }

    /// A contextual accessor defines a local body and references the contract at
    /// the same name. Never pick one of several compatible union properties.
    pub(crate) fn typescript_accessor_property(
        &self,
        body: &PreciseSymbolRecord,
    ) -> Option<PreciseSymbolRecord> {
        if !matches!(body.kind.as_str(), "getter" | "setter") {
            return None;
        }
        let id = &body.repository_id;
        let path = local_symbol_file(&body.symbol)?;
        if !SymbolLanguage::TypeScript.matches_path(Path::new(path))
            || !self.is_file_of_own_index(id, path)
        {
            return None;
        }
        let site = self.precise_definition_occurrence_for_symbol(id, &body.symbol)?;
        let mut properties = self
            .references_at(id, path, site.range)
            .filter_map(|(precise, name)| precise.symbol_record(id, name.symbol))
            .filter(|other| other.kind == "property" && other.display_name == body.display_name);
        let property = properties.next()?;
        properties.next().is_none().then_some(property)
    }

    /// Zero-based, half-open byte ranges of names on a one-based line.
    pub(crate) fn precise_names_in_line<'g>(
        &'g self,
        repository_id: &str,
        path: &'g str,
        line: usize,
    ) -> impl Iterator<Item = std::ops::Range<usize>> + 'g {
        self.occurrences_in_range(repository_id, path, (line, 1)..=(line, usize::MAX))
            .filter(|(_, name)| {
                name.start_line == name.end_line && name.start_column < name.end_column
            })
            .map(|(_, name)| name.start_column as usize..name.end_column as usize)
    }

    pub(crate) fn precise_definitions_in_line<'g>(
        &'g self,
        repository_id: &'g str,
        path: &'g str,
        line: usize,
    ) -> impl Iterator<Item = PreciseOccurrenceRecord> + 'g {
        self.precise_definitions_in(repository_id, path, (line, 1)..=(line, usize::MAX))
    }

    /// The definitions whose names start in the given range, in source order.
    pub(crate) fn precise_definitions_in<'g>(
        &'g self,
        repository_id: &'g str,
        path: &'g str,
        positions: std::ops::RangeInclusive<(usize, usize)>,
    ) -> impl Iterator<Item = PreciseOccurrenceRecord> + 'g {
        self.occurrences_in_range(repository_id, path, positions)
            .filter(|(_, occurrence)| is_definition(occurrence.roles))
            .map(move |(precise, occurrence)| precise.to_record(repository_id, path, occurrence))
    }

    fn occurrences_in_range<'g>(
        &'g self,
        repository_id: &str,
        path: &'g str,
        positions: std::ops::RangeInclusive<(usize, usize)>,
    ) -> impl Iterator<Item = (&'g PreciseRepository, StoredOccurrence)> + 'g {
        let precise = self.part_with_file(repository_id, path);
        let (from, to) = positions.into_inner();
        precise.into_iter().flat_map(move |precise| {
            let occurrences = precise.occurrences_in(path);
            let position =
                |it: &StoredOccurrence| (it.start_line as usize + 1, it.start_column as usize + 1);
            let start =
                occurrences.partition_point(|item| position(&item.unpack(&precise.wide)) < from);
            occurrences[start..]
                .iter()
                .map(|item| item.unpack(&precise.wide))
                .take_while(move |it| position(it) <= to)
                .map(move |occurrence| (precise, occurrence))
        })
    }

    /// Selects the latest-starting name covering the cursor, including the position just
    /// after the name. A shorthand reference such as `Server { port }` can resolve to both
    /// a field and a local variable, in that order. Nearby names are not a fallback.
    pub(crate) fn precise_symbols_at_location(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        column: Option<usize>,
    ) -> Vec<PreciseSymbolRecord> {
        let Some((precise, selected)) = self.occurrence_at(repository_id, path, line, column)
        else {
            return Vec::new();
        };
        let is_local = |symbol| is_local_symbol(precise.symbols.parts(symbol)[0]);
        let mut symbols = vec![selected.symbol];
        if !is_definition(selected.roles) {
            // A single span can dispatch to several declarations, including the
            // inspection hooks for different payloads of a Roc result.
            let labels = precise.symbol_labels[selected.symbol as usize];
            let kind = labels.map(|label| precise.labels.get(label.kind));
            let language = SymbolLanguage::from_path(Path::new(path));
            let is_jvm = |symbol| {
                resolver_of_symbol(precise.symbols.parts(symbol)[0])
                    .is_some_and(|resolver| resolver.name() == "jvm")
            };
            let kotlin_function = column.is_some()
                && language == Some(SymbolLanguage::Kotlin)
                && kind == Some("function")
                && is_jvm(selected.symbol);
            let roc_pattern = language == Some(SymbolLanguage::Roc) && kind == Some("field");
            let alternatives = kotlin_function
                || language == Some(SymbolLanguage::Goose)
                    && kind.is_some_and(goose_candidate_kind)
                || matches!(
                    (kind, language),
                    (
                        Some("property"),
                        Some(SymbolLanguage::TypeScript | SymbolLanguage::Kotlin)
                    ) | (Some("method"), Some(SymbolLanguage::Roc))
                );
            let occurrences = precise.occurrences_in(path);
            let start = (selected.start_line, selected.start_column);
            let first = occurrences.partition_point(|item| {
                let item = item.unpack(&precise.wide);
                (item.start_line, item.start_column) < start
            });
            for item in &occurrences[first..] {
                let other = item.unpack(&precise.wide);
                if (other.start_line, other.start_column) != start {
                    break;
                }
                // A private TypeScript factory's returned property and the bare
                // variable that calls it can both have file-local SCIP identities.
                let shared_binding = is_local(other.symbol) != is_local(selected.symbol)
                    || language == Some(SymbolLanguage::TypeScript)
                        && kind == Some("property")
                        && is_local(other.symbol)
                        && precise.symbol_labels[other.symbol as usize].is_some_and(|label| {
                            matches!(precise.labels.get(label.kind), "constant" | "variable")
                        })
                        && self.is_file_of_own_index(repository_id, path);
                // A Roc record pattern reads a field and declares a local at the same span.
                let binds_local =
                    roc_pattern && is_local(other.symbol) && is_definition(other.roles);
                if other.symbol != selected.symbol
                    && (other.end_line, other.end_column)
                        == (selected.end_line, selected.end_column)
                    && (other.roles == selected.roles || binds_local)
                    && is_selectable(precise, other.symbol)
                    && (shared_binding
                        || alternatives && precise.symbol_labels[other.symbol as usize] == labels)
                {
                    // Calls through a local alias can also reference the exported function.
                    // A cursor on the bare name selects its binding.
                    if matches!(
                        language,
                        Some(SymbolLanguage::TypeScript | SymbolLanguage::Lua)
                    ) && shared_binding
                        && self.is_file_of_own_index(repository_id, path)
                    {
                        let binding = if is_local(other.symbol) {
                            other.symbol
                        } else {
                            selected.symbol
                        };
                        return precise
                            .symbol_record(repository_id, binding)
                            .into_iter()
                            .collect();
                    }
                    symbols.push(other.symbol);
                    if !alternatives {
                        break;
                    }
                }
            }
            // The JVM resolver references both the `expect` function and its sole visible
            // `actual`. Only the latter implements the former. Methods can override, and
            // overloaded imports without this edge must remain separate choices.
            if kotlin_function
                && let &[a, b] = symbols.as_slice()
                && is_jvm(b)
            {
                let implements = |from, to| {
                    precise
                        .relationships
                        .binary_search(&StoredRelationship {
                            from,
                            to,
                            kind: PreciseRelationshipKind::Implementation,
                        })
                        .is_ok()
                };
                match (implements(a, b), implements(b, a)) {
                    (true, false) => symbols.truncate(1),
                    (false, true) => {
                        symbols.swap_remove(0);
                    }
                    _ => {}
                }
            }
        }
        symbols.sort_by_key(|symbol| is_local(*symbol));
        let records = symbols.into_iter();
        records
            .filter_map(|symbol| precise.symbol_record(repository_id, symbol))
            .collect()
    }

    fn occurrence_at(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        column: Option<usize>,
    ) -> Option<(&PreciseRepository, StoredOccurrence)> {
        let precise = self.part_with_file(repository_id, path)?;
        // TypeScript destructuring selects the local binding. Rust patterns jump to the field.
        let prefer_binding = SymbolLanguage::TypeScript.matches_path(Path::new(path));
        // A returned shorthand call can also reference its arrow. The written
        // member still navigates to the property, independent of symbol order.
        let prefer_property = prefer_binding && self.is_file_of_own_index(repository_id, path);
        // A JVM invocation names both the class and the selected overload. Only the
        // constructor is callable. Imports and type annotations still name the class.
        let prefer_constructor = column.is_some()
            && matches!(
                SymbolLanguage::from_path(Path::new(path)),
                Some(SymbolLanguage::Java | SymbolLanguage::Kotlin)
            );
        let selected = occurrences_at(precise, path, line, column)
            .filter(|found| is_selectable(precise, found.symbol))
            .min_by_key(|found| {
                let binding = prefer_binding
                    && is_definition(found.roles)
                    && is_local_symbol(precise.symbols.parts(found.symbol)[0]);
                let constructor = prefer_constructor
                    && !is_definition(found.roles)
                    && precise.symbol_labels[found.symbol as usize]
                        .is_some_and(|label| precise.labels.get(label.kind) == "constructor");
                let property = prefer_property
                    && precise.symbol_labels[found.symbol as usize]
                        .is_some_and(|label| precise.labels.get(label.kind) == "property");
                (
                    std::cmp::Reverse(found.start_column),
                    !(binding || constructor),
                    !property,
                    found.symbol,
                )
            })?;
        Some((precise, selected))
    }

    /// Requires sorted columns. Every column must match a name without a source declaration:
    /// either all external or all implicit block parameters, never a mixture.
    pub(crate) fn outside_name_at(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        columns: &[usize],
    ) -> Option<Vec<PreciseOccurrenceRecord>> {
        let precise = self.part_with_file(repository_id, path)?;
        let is_asked = |found: &StoredOccurrence| {
            let first = columns.partition_point(|column| *column <= found.start_column as usize);
            let next = columns.get(first);
            next.is_some_and(|column| *column <= found.end_column as usize + 1)
        };
        let found = occurrences_at(precise, path, line, None).filter(is_asked);
        let found = found.collect::<Vec<_>>();
        // An embedded Go field can declare a local member and reference an external type.
        let mut symbols = found.iter().map(|found| found.symbol).collect::<Vec<_>>();
        symbols.sort_unstable();
        symbols.dedup();
        let without_declaration = |symbol: &u32| {
            if is_selectable(precise, *symbol) {
                return false;
            }
            let text = precise.symbols.text(*symbol);
            if text == frigg_scip::IMPLICIT_BLOCK_PARAMETER {
                return symbols.len() == 1 && self.is_file_of_own_index(repository_id, path);
            }
            self.is_outside(repository_id, &text)
        };
        if !symbols.iter().all(without_declaration) {
            return None;
        }
        let names = columns.iter().map(|column| {
            let next = found.partition_point(|found| (found.start_column as usize) < *column);
            let name = found[..next].last()?;
            (*column <= name.end_column as usize + 1).then_some(*name)
        });
        let names = names.map(|name| Some(precise.to_record(repository_id, path, name?)));
        names.collect()
    }

    /// Only Frigg-generated indexes explicitly mark unresolved names as open.
    pub(crate) fn open_name_at(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        column: usize,
    ) -> Option<PreciseOccurrenceRecord> {
        let precise = self.part_with_file(repository_id, path)?;
        let is_open = |found: &StoredOccurrence| {
            let symbol = precise.symbols.parts(found.symbol)[0];
            symbol.starts_with(frigg_scip::OPEN_PREFIX)
        };
        let found = occurrences_at(precise, path, line, Some(column)).find(is_open)?;
        Some(precise.to_record(repository_id, path, found))
    }

    /// The resolver can suggest a declaration without ruling out an inherited member.
    pub(crate) fn jvm_declaration_hint(
        &self,
        repository_id: &str,
        path: &str,
        (line, column): (usize, usize),
        name: &str,
    ) -> Option<PreciseOccurrenceRecord> {
        let site = self.open_name_at(repository_id, path, line, column)?;
        let start = (line, site.range.start_column);
        let mut hints = self
            .occurrences_in_range(repository_id, path, start..=start)
            .filter(|(part, item)| {
                item.start_column == item.end_column
                    && item.start_line == item.end_line
                    && part.symbols.parts(item.symbol)[0].starts_with("frigg open jvm guess ")
            });
        let (part, hint) = hints.next()?;
        if hints.next().is_some() {
            return None;
        }
        let marker = part.symbols.text(hint.symbol);
        let mut candidates = part
            .symbols_maybe_named(name)
            .filter_map(|id| part.symbol_record(repository_id, id))
            .filter(|item| {
                item.display_name == name
                    && matches!(item.kind.as_str(), "method" | "function" | "property")
                    && frigg_scip::open_candidate_symbol("jvm", &item.symbol) == marker
            });
        let candidate = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        let mut definitions = self.occurrences_of(repository_id, &candidate.symbol, is_definition);
        let definition = definitions.next()?;
        definitions.next().is_none().then_some(definition)
    }

    /// Honor Frigg's explicit external marker. For other indexes, infer an external package
    /// only when the repository provides no symbol metadata or definitions for it.
    fn is_outside(&self, repository_id: &str, symbol: &str) -> bool {
        if symbol.starts_with(frigg_scip::SYMBOL_PREFIX) {
            return symbol.starts_with(frigg_scip::OUTSIDE_PREFIX);
        }
        let Some(package) = package_of(symbol) else {
            return false;
        };
        let is_defined = |precise: &PreciseRepository, symbol| {
            let positions = precise.symbol_index_by_symbol.range(symbol);
            let mut positions = precise.symbol_index[positions].iter();
            precise.symbol_labels[symbol as usize].is_some()
                || positions.any(|at| is_definition(precise.occurrence(*at).roles))
        };
        !self.precise_parts(repository_id).any(|precise| {
            let mut symbols = precise.symbols.starting_with(package);
            symbols.any(|symbol| is_defined(precise, symbol))
        })
    }

    pub(crate) fn has_precise_file(&self, repository_id: &str, path: &str) -> bool {
        self.part_with_file(repository_id, path).is_some()
    }

    pub(crate) fn precise_languages(&self, repository_id: &str) -> BTreeSet<SymbolLanguage> {
        self.precise_parts(repository_id)
            .flat_map(|precise| (0..precise.paths.len() as u32).map(|path| precise.paths.get(path)))
            .filter_map(|path| SymbolLanguage::of_names_in(Path::new(path)))
            .collect()
    }

    /// Infer language from the definition path, falling back to the first occurrence.
    pub(crate) fn language_of_precise_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Option<SymbolLanguage> {
        let place = self
            .precise_definition_occurrence_for_symbol(repository_id, symbol)
            .or_else(|| self.occurrences_of(repository_id, symbol, |_| true).next())?;
        SymbolLanguage::of_names_in(Path::new(&place.path))
    }

    pub(crate) fn is_file_of_own_index(&self, repository_id: &str, path: &str) -> bool {
        // Frigg emits the file symbol as the first occurrence in each document.
        let precise = self.part_with_file(repository_id, path);
        precise.is_some_and(|precise| {
            let first = precise.occurrences_in(path).first();
            first.is_some_and(|first| is_symbol_of_own_index(&precise.symbols.text(first.symbol)))
        })
    }

    /// Skip body parsing in files with only methods, fields and constructors.
    pub(crate) fn has_function_definition(&self, repository_id: &str, path: &str) -> bool {
        self.part_with_file(repository_id, path)
            .is_some_and(|part| {
                part.occurrences_in(path).iter().any(|site| {
                    is_definition(site.unpack(&part.wide).roles)
                        && part.symbol_labels[site.symbol as usize]
                            .is_some_and(|labels| part.labels.get(labels.kind) == "function")
                })
            })
    }

    /// Counts unresolved occurrences sharing the display name. For external targets, include
    /// external name-only references. Returns `None` for indexes without these markers.
    pub(crate) fn open_places_with_name_of(
        &self,
        repository_id: &str,
        target: &PreciseSymbolRecord,
    ) -> Option<usize> {
        // A proof parameter or dynamically registered function can have hidden uses.
        // The marker belongs to the exact binding, not to its namesakes or shadows.
        if let Some(path) = local_symbol_file(&target.symbol) {
            let language = SymbolLanguage::from_path(Path::new(path))?;
            let marker = match language {
                SymbolLanguage::Rattle => {
                    frigg_scip::open_candidate_symbol(language.as_str(), &target.symbol)
                }
                SymbolLanguage::Lua | SymbolLanguage::TypeScript => {
                    frigg_scip::escape_symbol(language.as_str(), &target.symbol)
                }
                _ => return None,
            };
            let part = self.part_with_symbol(repository_id, &marker)?;
            return Some(part.positions_of(&marker).len());
        }
        let name = &target.display_name;
        let outside = resolver_of_outside_name(&target.symbol);
        let resolver = outside.or_else(|| resolver_of_symbol(&target.symbol))?;
        let count = |symbol: String| {
            let Some(part) = self.part_with_symbol(repository_id, &symbol) else {
                return 0;
            };
            let positions = part.positions_of(&symbol);
            if resolver.name() != "go" {
                return positions.len();
            }
            positions
                .iter()
                .filter(|&&position| {
                    let place = part.occurrence(position);
                    let start = (place.start_line, place.start_column);
                    if start != (place.end_line, place.end_column) {
                        return true;
                    }
                    // Go marks only the alternate build's definition as incomplete.
                    let path = part.occurrence_record(repository_id, position).path;
                    let at = (start.0 as usize + 1, start.1 as usize + 1);
                    self.precise_definitions_in(repository_id, &path, at..=at)
                        .any(|declaration| declaration.symbol == target.symbol)
                })
                .count()
        };
        let mut open = count(resolver.open_symbol(name))
            + outside.map_or(0, |r| count(r.outside_symbol(name)));
        // Exported callbacks have a shared key. Guess markers already accompany an open name.
        if matches!(resolver.name(), "lua" | "typescript") && target.kind == "function" {
            open += count(frigg_scip::escape_symbol(resolver.name(), &target.symbol));
        }
        // Goose marks possible generic specializations alongside their links, not
        // with an open name that would also affect unrelated overloads.
        if resolver.name() == "goose" && goose_candidate_kind(&target.kind) {
            open += count(frigg_scip::open_candidate_symbol(
                resolver.name(),
                &target.symbol,
            ));
        }
        Some(open)
    }

    /// Implementation-only markers belong to an exact target, possibly in another file.
    pub(crate) fn open_implementation_places(
        &self,
        repository_id: &str,
        target: &PreciseSymbolRecord,
    ) -> Option<usize> {
        let mut count = self.open_places_with_name_of(repository_id, target)?;
        if let Some(resolver) = resolver_of_symbol(&target.symbol)
            && resolver.name() == "go"
        {
            let marker = frigg_scip::open_implementation_symbol(resolver.name(), &target.symbol);
            if let Some(part) = self.part_with_symbol(repository_id, &marker) {
                count += part.positions_of(&marker).len();
            }
        }
        Some(count)
    }

    fn nonlocal_symbols_named<'a>(
        part: &'a PreciseRepository,
        repository_id: &'a str,
        name: &'a str,
    ) -> impl Iterator<Item = PreciseSymbolRecord> + 'a {
        part.symbols_maybe_named(name)
            .filter_map(move |symbol| part.symbol_record(repository_id, symbol))
            .filter(move |item| item.display_name == name && !is_local_symbol(&item.symbol))
    }

    /// Invert the reference guess only in the definition's own file. No need to
    /// enumerate nearby files or read other occurrences to check this one site.
    pub(crate) fn python_field_hint(
        &self,
        site: &PreciseOccurrenceRecord,
        name: &str,
        line: &str,
    ) -> Option<PreciseOccurrenceRecord> {
        let id = &site.repository_id;
        let part = self.part_with_file(id, &site.path)?;
        let mut named = Self::nonlocal_symbols_named(part, id, name);
        let field = named.next()?;
        let resolver = resolver_of_symbol(&field.symbol)?;
        if field.kind != "field"
            || named.next().is_some()
            || resolver.name() != "python"
            || site.symbol != resolver.open_symbol(name)
            || !resolver.can_guess(&frigg_scip::Guess {
                symbol: &field.symbol,
                name,
                before: line.get(..site.range.start_column - 1)?,
                written: name,
                after: line.get(site.range.end_column - 1..)?,
            })
        {
            return None;
        }
        let definition = self.precise_definition_occurrence_for_symbol(id, &field.symbol)?;
        (definition.path == site.path).then_some(definition)
    }

    /// The proximity fallback needs a unique name across the part. A resolver may instead
    /// identify a candidate at a specific open site using its lexical scope.
    pub(crate) fn open_places_near(
        &self,
        repository_id: &str,
        target: &PreciseSymbolRecord,
        require_hint: bool,
    ) -> Vec<PreciseOccurrenceRecord> {
        let Some(resolver) = resolver_of_symbol(&target.symbol) else {
            return Vec::new();
        };
        let Some((precise, symbol)) = self
            .precise_parts(repository_id)
            .find_map(|part| Some((part, part.symbols.find(&target.symbol)?)))
        else {
            return Vec::new();
        };
        let open = resolver.open_symbol(&target.display_name);
        let open = precise.positions_of(&open);
        if open.is_empty() {
            return Vec::new();
        }
        let dispatch = resolver.name() == "lua" && target.display_name == "__call";
        let marker = (dispatch
            || matches!(
                (resolver.name(), target.kind.as_str()),
                ("jvm" | "typescript", "function" | "method") | ("jvm", "property")
            ))
        .then(|| frigg_scip::open_candidate_symbol(resolver.name(), &target.symbol));
        let marker = marker.and_then(|marker| precise.symbols.find(&marker));
        // Neither a callback nor a callable table is identified by name alone.
        let unique = !require_hint
            && !dispatch
            && resolver.name() != "typescript"
            && !Self::nonlocal_symbols_named(precise, repository_id, &target.display_name)
                .any(|other| other.symbol != target.symbol);
        if !unique && marker.is_none() {
            return Vec::new();
        }
        let mut can_guess = precise.guess_candidates_for(symbol, unique, marker);
        let open = open.iter().filter(|position| can_guess(**position));
        open.map(|position| precise.occurrence_record(repository_id, *position))
            .collect()
    }

    /// Outgoing relationships ordered by target and kind.
    pub fn precise_relationships_from_symbol(
        &self,
        repository_id: &str,
        from_symbol: &str,
    ) -> Vec<PreciseRelationshipRecord> {
        let Some(precise) = self.part_with_symbol(repository_id, from_symbol) else {
            return Vec::new();
        };
        precise
            .relationships_from(from_symbol)
            .iter()
            .map(|relationship| precise.relationship_record(repository_id, relationship))
            .collect()
    }

    /// Incoming precise relationships filtered to the requested kinds (e.g. implementations only).
    pub fn precise_relationships_to_symbol_by_kinds(
        &self,
        repository_id: &str,
        to_symbol: &str,
        kinds: &[PreciseRelationshipKind],
    ) -> Vec<PreciseRelationshipRecord> {
        let Some(precise) = self.part_with_symbol(repository_id, to_symbol) else {
            return Vec::new();
        };
        precise
            .relationships_to(to_symbol)
            .filter(|relationship| kinds.contains(&relationship.kind))
            .map(|relationship| precise.relationship_record(repository_id, relationship))
            .collect()
    }

    /// Orders matches by quality, then nonlocal before local, then SCIP identifier.
    pub fn matching_precise_symbols_for_navigation(
        &self,
        repository_id: &str,
        symbol_query: &str,
        fallback_symbol_name: &str,
    ) -> Vec<PreciseSymbolRecord> {
        let mut ranked = self
            .precise_parts(repository_id)
            .flat_map(|precise| {
                ranked_navigation_symbols(precise, symbol_query, fallback_symbol_name).map(
                    move |(rank, symbol)| (rank, precise.symbols.parts(symbol), symbol, precise),
                )
            })
            .collect::<Vec<_>>();
        ranked
            .sort_unstable_by_key(|(rank, parts, _, _)| (*rank, is_local_symbol(parts[0]), *parts));
        ranked
            .into_iter()
            .filter_map(|(_, _, symbol, precise)| precise.symbol_record(repository_id, symbol))
            .collect()
    }
}

pub(crate) fn is_symbol_of_own_index(symbol: &str) -> bool {
    resolver_of_symbol(symbol).is_some()
}

pub(crate) fn is_open_in_own_index(symbol: &str) -> bool {
    symbol.starts_with(frigg_scip::OPEN_PREFIX)
}

/// Package identity excludes the version so references across versions match.
fn package_of(symbol: &str) -> Option<&str> {
    let mut spaces = 0;
    let mut bytes = symbol.bytes().enumerate().peekable();
    while let Some((at, byte)) = bytes.next() {
        // Doubled spaces escape literal spaces in SCIP names.
        if byte == b' ' && bytes.next_if(|(_, next)| *next == b' ').is_none() {
            spaces += 1;
            if spaces == 3 {
                return Some(&symbol[..=at]);
            }
        }
    }
    None
}

fn occurrences_at<'g>(
    precise: &'g PreciseRepository,
    path: &str,
    line: usize,
    column: Option<usize>,
) -> impl Iterator<Item = StoredOccurrence> + use<'g> {
    let is_there = move |occurrence: &StoredOccurrence| {
        let [start, end] = [occurrence.start_column, occurrence.end_column];
        let columns = start as usize + 1..=end as usize + 1;
        // Empty or multiline module ranges must not shadow names under the cursor.
        occurrence.start_line == occurrence.end_line
            && start < end
            && occurrence.start_line as usize + 1 == line
            && column.is_none_or(|column| columns.contains(&column))
    };
    precise
        .occurrences_in(path)
        .iter()
        .map(|item| item.unpack(&precise.wide))
        .filter(is_there)
}

/// Local symbols need no metadata; unresolved placeholders are not navigation targets.
fn is_selectable(precise: &PreciseRepository, symbol: u32) -> bool {
    precise.symbol_labels[symbol as usize].is_some()
        || is_local_symbol(precise.symbols.parts(symbol)[0])
}

pub(super) fn is_definition(roles: u32) -> bool {
    roles & SCIP_SYMBOL_ROLE_DEFINITION != 0
}

fn ranked_navigation_symbols(
    precise: &PreciseRepository,
    symbol_query: &str,
    fallback_symbol_name: &str,
) -> impl Iterator<Item = (u8, u32)> {
    let mut symbols = precise
        .symbols_maybe_named(symbol_query)
        .chain(precise.symbols_maybe_named(fallback_symbol_name))
        .chain(precise.symbols.find(symbol_query))
        .collect::<Vec<_>>();
    symbols.sort_unstable();
    symbols.dedup();
    symbols.into_iter().filter_map(move |symbol| {
        let labels = precise.symbol_labels[symbol as usize]?;
        let rank = precise_navigation_symbol_rank(
            &precise.symbols.text(symbol),
            precise.labels.get(labels.display_name),
            symbol_query,
            fallback_symbol_name,
        )?;
        Some((rank, symbol))
    })
}

/// Lower rank is a better navigation match; `None` when neither query nor fallback applies.
fn precise_navigation_symbol_rank(
    symbol: &str,
    display_name: &str,
    symbol_query: &str,
    fallback_symbol_name: &str,
) -> Option<u8> {
    let symbol_tail = symbol_tail(symbol);
    if symbol == symbol_query {
        return Some(0);
    }
    if display_name == symbol_query {
        return Some(1);
    }
    if symbol_tail == symbol_query {
        return Some(2);
    }
    if display_name.eq_ignore_ascii_case(symbol_query) {
        return Some(3);
    }
    if symbol_tail.eq_ignore_ascii_case(symbol_query) {
        return Some(4);
    }
    if display_name == fallback_symbol_name {
        return Some(5);
    }
    if symbol_tail == fallback_symbol_name {
        return Some(6);
    }
    if display_name.eq_ignore_ascii_case(fallback_symbol_name) {
        return Some(7);
    }
    if symbol_tail.eq_ignore_ascii_case(fallback_symbol_name) {
        return Some(8);
    }

    None
}
