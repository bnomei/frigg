//! What parsing one source file yields, in a form that can be stored and read back.
//!
//! Extraction depends only on the file's path, its bytes and the extractor code. Stored facts carry
//! all three in their key, so an index run parses only files whose content changed and can never
//! pick up the result of an older version of a file.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{
    SourceSpan, SymbolDefinition, SymbolKind, assign_symbol_identity_path,
    extract_blade_source_evidence_from_source, extract_php_source_evidence_from_source,
    extract_symbols_from_source_with_identity_path,
};
use crate::domain::{FriggError, FriggResult};
use crate::languages::{
    BladeRelationEvidence, BladeRelationKind, BladeSourceEvidence, FluxComponentHint,
    PhpLiteralEvidence, PhpSourceEvidence, PhpTargetEvidence, PhpTargetEvidenceKind,
    PhpTypeEvidence, PhpTypeEvidenceKind, SymbolLanguage,
};

/// Raise this when symbol or evidence extraction, a grammar, or the encoding changes what a file
/// yields. The crate version is part of the key too, so a release never reads older facts.
const SOURCE_FACTS_VERSION: u32 = 1;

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

impl SourceFacts {
    pub(crate) fn extract(
        language: SymbolLanguage,
        path: &Path,
        identity_path: &Path,
        source: &str,
    ) -> FriggResult<Self> {
        let symbols =
            extract_symbols_from_source_with_identity_path(language, path, identity_path, source)?;
        let evidence = match language {
            _ if symbols.is_empty() => None,
            SymbolLanguage::Php => Some(SourceEvidence::Php(
                extract_php_source_evidence_from_source(path, source, &symbols)?,
            )),
            SymbolLanguage::Blade => Some(SourceEvidence::Blade(
                extract_blade_source_evidence_from_source(source, &symbols),
            )),
            _ => None,
        };
        Ok(Self { symbols, evidence })
    }

    pub(crate) fn encode(&self) -> FriggResult<Vec<u8>> {
        let mut index_by_id = HashMap::new();
        for (index, symbol) in self.symbols.iter().enumerate() {
            index_by_id
                .entry(symbol.stable_id.as_str())
                .or_insert(index);
        }
        let owner = |id: &Option<String>| id.as_deref().map(|id| index_by_id[id]);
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
                        .map(|(id, name)| (index_by_id[id.as_str()], name.as_str()))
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
        identity_path: &Path,
    ) -> Option<Self> {
        let encoded = serde_json::from_slice::<EncodedFacts<String>>(bytes).ok()?;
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
                    stable_id: String::new(),
                    language,
                    kind,
                    name,
                    path: path.to_path_buf(),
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
        assign_symbol_identity_path(&mut symbols, identity_path);

        let id = |index: usize| Some(symbols.get(index)?.stable_id.clone());
        // The outer option is a position that does not exist, the inner one a row without an owner.
        let owner = |index: Option<usize>| match index {
            Some(index) => id(index).map(Some),
            None => Some(None),
        };
        let evidence = match encoded.evidence {
            None => None,
            Some(EncodedEvidence::Php {
                canonical_names,
                types,
                targets,
                literals,
            }) => Some(SourceEvidence::Php(PhpSourceEvidence {
                canonical_names_by_stable_id: canonical_names
                    .into_iter()
                    .map(|(index, name)| Some((id(index)?, name)))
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
        Some(Self { symbols, evidence })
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
        let extracted = SourceFacts::extract(language, &absolute, Path::new(path), source)
            .expect("extract facts");
        let read_back = SourceFacts::decode(
            &extracted.encode().expect("encode facts"),
            language,
            &absolute,
            Path::new(path),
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
class Report {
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
