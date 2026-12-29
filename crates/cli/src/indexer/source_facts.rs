//! What parsing one source file yields, in a form that can be stored and read back.
//!
//! Extraction depends only on the file's path, its bytes and the extractor code. Stored facts carry
//! all three in their key, so index runs and requests parse only files whose content changed and can
//! never pick up the result of an older version of a file.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use frigg_syntax::Tree;
use serde::{Deserialize, Serialize};

use super::{
    SourceSpan, StableSymbolId, SymbolDefinition, SymbolKind, assign_symbol_identity_path,
    extract_blade_source_evidence_from_source, extract_symbols_and_tree,
};
use crate::domain::{FriggError, FriggResult};
use crate::graph::RelationKind;
use crate::languages::{
    BladeRelationEvidence, BladeRelationKind, BladeSourceEvidence, FluxComponentHint,
    PhpDeclarationRelation, PhpLiteralEvidence, PhpSourceEvidence, PhpTargetEvidence,
    PhpTargetEvidenceKind, PhpTypeEvidence, PhpTypeEvidenceKind, SymbolLanguage,
    extract_php_source_evidence_from_tree,
};
use crate::storage::{SourceFactsRecord, Storage, StorageSession, resolve_provenance_db_path};

/// Raise this when symbol or evidence extraction, a grammar, or the encoding changes what a file
/// yields. The crate version is part of the key too, so a release never reads older facts.
const SOURCE_FACTS_VERSION: u32 = 18;

const PHP_DECLARATION_KINDS: [RelationKind; 2] = [RelationKind::Extends, RelationKind::Implements];
const PHP_TYPE_KINDS: [PhpTypeEvidenceKind; 5] = [
    PhpTypeEvidenceKind::Parameter,
    PhpTypeEvidenceKind::Return,
    PhpTypeEvidenceKind::Property,
    PhpTypeEvidenceKind::PromotedProperty,
    PhpTypeEvidenceKind::Catch,
];
const PHP_TARGET_KINDS: [PhpTargetEvidenceKind; 4] = [
    PhpTargetEvidenceKind::Attribute,
    PhpTargetEvidenceKind::ClassString,
    PhpTargetEvidenceKind::Instantiation,
    PhpTargetEvidenceKind::CallableLiteral,
];
const BLADE_RELATION_KINDS: [BladeRelationKind; 5] = [
    BladeRelationKind::Extends,
    BladeRelationKind::Include,
    BladeRelationKind::Component,
    BladeRelationKind::Yield,
    BladeRelationKind::DynamicComponent,
];

/// Symbols of one source file and the evidence that links them to other files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceFacts {
    pub(crate) symbols: Vec<SymbolDefinition>,
    /// Absent for files without symbols: evidence only ever links symbols.
    pub(crate) evidence: Option<SourceEvidence>,
    /// The parser gave up on the file, so it has no symbols. Stored as facts of zero bytes.
    pub(crate) parser_gave_up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SourceEvidence {
    Php(PhpSourceEvidence),
    Blade(BladeSourceEvidence),
}

/// Stored shape of [`SourceFacts`]. Symbols are referred to by position, because their stable ids
/// are long hashes that follow from the path, kind, name and span.
#[derive(Serialize, Deserialize)]
struct EncodedFacts<S> {
    symbols: Vec<(SymbolKind, S, [usize; 6])>,
    evidence: Option<EncodedEvidence<S>>,
}

/// Kind, name and line of the declaration, position in [`PHP_DECLARATION_KINDS`], target name.
type EncodedDeclaration<S> = (SymbolKind, S, usize, usize, S);
/// Owner position, position in [`PHP_TYPE_KINDS`], target name, line.
type EncodedType<S> = (Option<usize>, usize, S, usize);
/// Owner position, position in [`PHP_TARGET_KINDS`], target name, member name, line.
type EncodedTarget<S> = (Option<usize>, usize, S, Option<S>, usize);
/// Owner position, array keys, named arguments, line.
type EncodedLiteral<S> = (Option<usize>, Vec<S>, Vec<S>, usize);
/// Owner position, position in [`BLADE_RELATION_KINDS`], target name, target symbol kind, line.
type EncodedRelation<S> = (Option<usize>, usize, S, SymbolKind, usize);

#[derive(Serialize, Deserialize)]
enum EncodedEvidence<S> {
    Php {
        canonical_names: Vec<(usize, S)>,
        declarations: Vec<EncodedDeclaration<S>>,
        types: Vec<EncodedType<S>>,
        targets: Vec<EncodedTarget<S>>,
        literals: Vec<EncodedLiteral<S>>,
    },
    Blade {
        relations: Vec<EncodedRelation<S>>,
        livewire_components: Vec<S>,
        wire_directives: Vec<S>,
        flux_components: Vec<S>,
        flux_hints: BTreeMap<String, FluxComponentHint>,
    },
}

/// Identifies the exact content and extractor that produced stored facts.
pub(crate) fn source_facts_key(content_digest: &str) -> String {
    format!(
        "{}/{SOURCE_FACTS_VERSION}/{content_digest}",
        env!("CARGO_PKG_VERSION")
    )
}

/// Whether `key` is [`source_facts_key`] of this content.
pub(crate) fn is_source_facts_key(key: &str, content_digest: &str) -> bool {
    static KEY_WITHOUT_DIGEST: LazyLock<String> = LazyLock::new(|| source_facts_key(""));
    key.strip_suffix(content_digest) == Some(&KEY_WITHOUT_DIGEST)
}

impl SourceFacts {
    pub(crate) fn extract(
        language: SymbolLanguage,
        path: &Path,
        identity_path: Option<&Path>,
        source: &str,
    ) -> FriggResult<Self> {
        let (symbols, tree) = extract_symbols_and_tree(language, path, identity_path, source)?;
        let parser_gave_up = tree.as_ref().is_some_and(Tree::parser_gave_up);
        let evidence = match (language, tree) {
            _ if symbols.is_empty() => None,
            (SymbolLanguage::Php, Some(tree)) => Some(SourceEvidence::Php(
                extract_php_source_evidence_from_tree(source, &tree, &symbols),
            )),
            (SymbolLanguage::Blade, _) => Some(SourceEvidence::Blade(
                extract_blade_source_evidence_from_source(source, &symbols),
            )),
            _ => None,
        };
        Ok(Self {
            symbols,
            evidence,
            parser_gave_up,
        })
    }

    pub(crate) fn encode(&self) -> FriggResult<Vec<u8>> {
        if self.parser_gave_up {
            return Ok(Vec::new());
        }
        let mut index_by_id = HashMap::new();
        // Only evidence refers to symbols.
        let referred_symbols = self.evidence.as_ref().map(|_| &self.symbols);
        for (index, symbol) in referred_symbols.into_iter().flatten().enumerate() {
            index_by_id.entry(symbol.stable_id).or_insert(index);
        }
        let owner = |id: &Option<StableSymbolId>| id.map(|id| index_by_id[&id]);
        let encoded = EncodedFacts::<&str> {
            symbols: self
                .symbols
                .iter()
                .map(|symbol| {
                    let span = &symbol.span;
                    (
                        symbol.kind,
                        symbol.name.as_str(),
                        [
                            span.start_byte,
                            span.end_byte,
                            span.start_line,
                            span.start_column,
                            span.end_line,
                            span.end_column,
                        ],
                    )
                })
                .collect(),
            evidence: self.evidence.as_ref().map(|evidence| match evidence {
                SourceEvidence::Php(evidence) => EncodedEvidence::Php {
                    canonical_names: evidence
                        .canonical_names_by_stable_id
                        .iter()
                        .map(|(id, name)| (index_by_id[id], name.as_str()))
                        .collect(),
                    declarations: evidence
                        .declaration_relations
                        .iter()
                        .map(|row| {
                            (
                                row.source_kind,
                                row.source_name.as_str(),
                                row.source_line,
                                position(&PHP_DECLARATION_KINDS, &row.relation),
                                row.target_name.as_str(),
                            )
                        })
                        .collect(),
                    types: evidence
                        .type_evidence
                        .iter()
                        .map(|row| {
                            (
                                owner(&row.owner_symbol_id),
                                position(&PHP_TYPE_KINDS, &row.kind),
                                row.target_canonical_name.as_str(),
                                row.line,
                            )
                        })
                        .collect(),
                    targets: evidence
                        .target_evidence
                        .iter()
                        .map(|row| {
                            (
                                owner(&row.owner_symbol_id),
                                position(&PHP_TARGET_KINDS, &row.kind),
                                row.target_canonical_name.as_str(),
                                row.target_member_name.as_deref(),
                                row.line,
                            )
                        })
                        .collect(),
                    literals: evidence
                        .literal_evidence
                        .iter()
                        .map(|row| {
                            (
                                owner(&row.owner_symbol_id),
                                texts(&row.array_keys),
                                texts(&row.named_arguments),
                                row.line,
                            )
                        })
                        .collect(),
                },
                SourceEvidence::Blade(evidence) => EncodedEvidence::Blade {
                    relations: evidence
                        .relations
                        .iter()
                        .map(|row| {
                            (
                                owner(&row.owner_symbol_id),
                                position(&BLADE_RELATION_KINDS, &row.kind),
                                row.target_name.as_str(),
                                row.target_symbol_kind,
                                row.line,
                            )
                        })
                        .collect(),
                    livewire_components: texts(&evidence.livewire_components),
                    wire_directives: texts(&evidence.wire_directives),
                    flux_components: texts(&evidence.flux_components),
                    flux_hints: evidence.flux_hints.clone(),
                },
            }),
        };
        serde_json::to_vec(&encoded)
            .map_err(|err| FriggError::Internal(format!("failed to encode source facts: {err}")))
    }

    /// Returns `None` when the bytes are not facts this build wrote, so the caller parses the file.
    pub(crate) fn decode(
        bytes: &[u8],
        language: SymbolLanguage,
        path: &Path,
        identity_path: Option<&Path>,
    ) -> Option<Self> {
        if bytes.is_empty() {
            return Some(Self {
                symbols: Vec::new(),
                evidence: None,
                parser_gave_up: true,
            });
        }
        let encoded = serde_json::from_slice::<EncodedFacts<String>>(bytes).ok()?;
        let path = Arc::<Path>::from(path);
        let mut symbols = encoded
            .symbols
            .into_iter()
            .map(|(kind, name, span)| {
                let [
                    start_byte,
                    end_byte,
                    start_line,
                    start_column,
                    end_line,
                    end_column,
                ] = span;
                SymbolDefinition {
                    stable_id: StableSymbolId::default(),
                    language,
                    kind,
                    name,
                    path: Arc::clone(&path),
                    line: start_line,
                    span: SourceSpan {
                        start_byte,
                        end_byte,
                        start_line,
                        start_column,
                        end_line,
                        end_column,
                    },
                }
            })
            .collect::<Vec<_>>();
        if let Some(identity_path) = identity_path {
            assign_symbol_identity_path(&mut symbols, identity_path);
        }

        let id = |index: usize| Some(symbols.get(index)?.stable_id);
        // The outer option is a position that does not exist, the inner one a row without an owner.
        let owner = |index: Option<usize>| match index {
            Some(index) => id(index).map(Some),
            None => Some(None),
        };
        let evidence = match encoded.evidence {
            None => None,
            Some(EncodedEvidence::Php {
                canonical_names,
                declarations,
                types,
                targets,
                literals,
            }) => Some(SourceEvidence::Php(PhpSourceEvidence {
                canonical_names_by_stable_id: canonical_names
                    .into_iter()
                    .map(|(index, name)| Some((id(index)?, name)))
                    .collect::<Option<_>>()?,
                declaration_relations: declarations
                    .into_iter()
                    .map(
                        |(source_kind, source_name, source_line, relation, target_name)| {
                            Some(PhpDeclarationRelation {
                                source_kind,
                                source_name,
                                source_line,
                                target_name,
                                relation: *PHP_DECLARATION_KINDS.get(relation)?,
                            })
                        },
                    )
                    .collect::<Option<_>>()?,
                type_evidence: types
                    .into_iter()
                    .map(|(index, kind, target_canonical_name, line)| {
                        Some(PhpTypeEvidence {
                            owner_symbol_id: owner(index)?,
                            kind: *PHP_TYPE_KINDS.get(kind)?,
                            target_canonical_name,
                            line,
                        })
                    })
                    .collect::<Option<_>>()?,
                target_evidence: targets
                    .into_iter()
                    .map(
                        |(index, kind, target_canonical_name, target_member_name, line)| {
                            Some(PhpTargetEvidence {
                                owner_symbol_id: owner(index)?,
                                kind: *PHP_TARGET_KINDS.get(kind)?,
                                target_canonical_name,
                                target_member_name,
                                line,
                            })
                        },
                    )
                    .collect::<Option<_>>()?,
                literal_evidence: literals
                    .into_iter()
                    .map(|(index, array_keys, named_arguments, line)| {
                        Some(PhpLiteralEvidence {
                            owner_symbol_id: owner(index)?,
                            array_keys,
                            named_arguments,
                            line,
                        })
                    })
                    .collect::<Option<_>>()?,
            })),
            Some(EncodedEvidence::Blade {
                relations,
                livewire_components,
                wire_directives,
                flux_components,
                flux_hints,
            }) => Some(SourceEvidence::Blade(BladeSourceEvidence {
                relations: relations
                    .into_iter()
                    .map(|(index, kind, target_name, target_symbol_kind, line)| {
                        Some(BladeRelationEvidence {
                            owner_symbol_id: owner(index)?,
                            kind: *BLADE_RELATION_KINDS.get(kind)?,
                            target_name,
                            target_symbol_kind,
                            line,
                        })
                    })
                    .collect::<Option<_>>()?,
                livewire_components,
                wire_directives,
                flux_components,
                flux_hints,
            })),
        };
        Some(Self {
            symbols,
            evidence,
            parser_gave_up: false,
        })
    }
}

/// Parse results that the last index run stored, by repository-relative path. They only save
/// parsing, so a database that cannot be read is the same as one without them.
#[derive(Default)]
pub(crate) struct StoredSourceFacts(HashMap<String, SourceFactsRecord>);

impl StoredSourceFacts {
    /// Loads the stored facts of the files whose path satisfies `wanted`.
    pub(crate) fn load(root: &Path, repository_id: &str, wanted: impl Fn(&str) -> bool) -> Self {
        Self::open(root)
            .and_then(|session| session.load_source_facts(repository_id, wanted).ok())
            .into_iter()
            .flatten()
            .collect()
    }

    /// Loads the stored facts of one file from the database that [`Self::open`] returned.
    pub(crate) fn load_file(
        session: Option<&StorageSession>,
        repository_id: &str,
        relative_path: &str,
    ) -> Self {
        session
            .and_then(|session| {
                let record = session.load_file_source_facts(repository_id, relative_path);
                record.ok().flatten()
            })
            .into_iter()
            .collect()
    }

    pub(crate) fn open(root: &Path) -> Option<StorageSession> {
        let db_path = resolve_provenance_db_path(root).ok()?;
        db_path
            .exists()
            .then(|| Storage::new(db_path).open_session().ok())?
    }

    /// Files that define a symbol with exactly this name, as the last index run saw them.
    pub(crate) fn files_that_define(&self, name: &str) -> impl Iterator<Item = &str> {
        self.0.values().filter_map(move |record| {
            let facts = serde_json::from_slice::<EncodedFacts<String>>(&record.facts).ok()?;
            let defines = facts.symbols.iter().any(|(_, symbol, _)| symbol == name);
            defines.then_some(record.path.as_str())
        })
    }

    /// Facts of a file with this source, whose hash is `hash`. Returns `None` when the file cannot
    /// be parsed.
    pub(crate) fn current(
        &self,
        path: &Path,
        relative_path: &str,
        source: &str,
        hash: &blake3::Hash,
    ) -> Option<SourceFacts> {
        self.stored(path, relative_path, hash).or_else(|| {
            let language = SymbolLanguage::from_path(path)?;
            SourceFacts::extract(language, path, Some(Path::new(relative_path)), source).ok()
        })
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    /// Whether the facts of a file are stored that came from the bytes with this hash.
    pub(crate) fn is_current(&self, relative_path: &str, hash: &blake3::Hash) -> bool {
        self.0
            .get(relative_path)
            .is_some_and(|record| record.content_key == source_facts_key(&hash.to_hex()))
    }

    /// The stored facts of a file, if they came from the bytes with this hash.
    pub(crate) fn stored(
        &self,
        path: &Path,
        relative_path: &str,
        hash: &blake3::Hash,
    ) -> Option<SourceFacts> {
        let language = SymbolLanguage::from_path(path)?;
        self.is_current(relative_path, hash).then_some(())?;
        SourceFacts::decode(
            &self.0.get(relative_path)?.facts,
            language,
            path,
            Some(Path::new(relative_path)),
        )
    }
}

impl FromIterator<SourceFactsRecord> for StoredSourceFacts {
    fn from_iter<T: IntoIterator<Item = SourceFactsRecord>>(records: T) -> Self {
        let records = records.into_iter();
        Self(
            records
                .map(|record| (record.path.clone(), record))
                .collect(),
        )
    }
}

fn position<T: PartialEq>(kinds: &[T], kind: &T) -> usize {
    kinds
        .iter()
        .position(|candidate| candidate == kind)
        .expect("every evidence kind is listed")
}

fn texts(values: &[String]) -> Vec<&str> {
    values.iter().map(String::as_str).collect()
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    fn stored_and_read_back(path: &str, source: &str) -> (SourceFacts, Option<SourceFacts>) {
        let absolute = Path::new("/workspace").join(path);
        let language = SymbolLanguage::from_path(&absolute).expect("supported language");
        let extracted = SourceFacts::extract(language, &absolute, Some(Path::new(path)), source)
            .expect("extract facts");
        let read_back = SourceFacts::decode(
            &extracted.encode().expect("encode facts"),
            language,
            &absolute,
            Some(Path::new(path)),
        );
        (extracted, read_back)
    }

    #[test]
    fn php_facts_read_back_as_extracted() {
        let (extracted, read_back) = stored_and_read_back(
            "app/Report.php",
            r#"<?php
namespace App;
#[Attribute]
class Report extends Document implements Sendable, \Countable {
    private Clock $clock;
    public function __construct(private Mailer $mailer) {}
    public function send(User $user): Result {
        try { return new Result(status: 1, options: ['key' => Mailer::class]); }
        catch (Failure $failure) { return [Mailer::class, 'retry']; }
    }
}
"#,
        );
        let Some(SourceEvidence::Php(evidence)) = &extracted.evidence else {
            panic!("expected PHP evidence");
        };
        let mut type_kinds = evidence
            .type_evidence
            .iter()
            .map(|row| row.kind)
            .collect::<Vec<_>>();
        type_kinds.sort();
        type_kinds.dedup();
        assert_eq!(type_kinds, PHP_TYPE_KINDS);
        let mut target_kinds = evidence
            .target_evidence
            .iter()
            .map(|row| row.kind)
            .collect::<Vec<_>>();
        target_kinds.sort();
        target_kinds.dedup();
        assert_eq!(target_kinds, PHP_TARGET_KINDS);
        let mut declaration_kinds = evidence
            .declaration_relations
            .iter()
            .map(|row| row.relation)
            .collect::<Vec<_>>();
        declaration_kinds.sort();
        declaration_kinds.dedup();
        assert_eq!(
            declaration_kinds,
            [RelationKind::Implements, RelationKind::Extends]
        );
        assert!(!evidence.canonical_names_by_stable_id.is_empty());
        assert!(!evidence.literal_evidence.is_empty());
        assert_eq!(read_back.as_ref(), Some(&extracted));
    }

    #[test]
    fn blade_facts_read_back_as_extracted() {
        let (extracted, read_back) = stored_and_read_back(
            "resources/views/invoice.blade.php",
            "@extends('layout')\n@include('partials.total')\n@component('card')\n@yield('body')\n\
             <livewire:counter wire:click=\"add\" />\n<flux:button variant=\"primary\" />\n\
             <x-dynamic-component component=\"alert\" />\n<x-slot:footer></x-slot:footer>\n",
        );
        let Some(SourceEvidence::Blade(evidence)) = &extracted.evidence else {
            panic!("expected Blade evidence");
        };
        assert!(BLADE_RELATION_KINDS.iter().all(|kind| {
            evidence
                .relations
                .iter()
                .any(|relation| relation.kind == *kind)
        }));
        assert!(!evidence.livewire_components.is_empty());
        assert!(!evidence.wire_directives.is_empty());
        assert!(!evidence.flux_components.is_empty());
        assert!(!evidence.flux_hints.is_empty());
        assert_eq!(read_back.as_ref(), Some(&extracted));
    }
}
