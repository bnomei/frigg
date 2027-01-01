//! Adapts [`Language`] implementations to the byte-oriented [`Resolver`] interface.

use std::io;

use frigg_scip::{Document, Guess, Language, Role, Summary, SymbolKind};

use crate::{
    SCIP_SYMBOL_ROLE_DEFINITION, ScipDocument, ScipOccurrence, ScipRange, ScipRelationship,
    ScipSymbol, ScipSymbolKind, put_document,
};

/// Reads a repository-relative path, returning `None` for unavailable text.
/// Workers may read the same file more than once.
pub type ReadText<'a> = &'a (dyn Fn(&str) -> Option<String> + Sync);
/// Receives one tagged `Index.documents` field, or `None` to reuse the previous bytes.
pub type TakeDocument<'a> = &'a mut (dyn FnMut(&str, Option<Vec<u8>>) -> io::Result<()> + Send);

/// Incremental SCIP indexer. [`Language`] implementations use [`frigg_scip::update`];
/// resolvers with their own state format can implement this trait directly.
pub trait Resolver: Sync {
    /// Resolver identifier shared by SCIP symbol prefixes and index directories.
    fn name(&self) -> &'static str;
    /// Changes when identical inputs can produce different index results.
    fn version(&self) -> u64;
    /// Classifies a repository path, returning `None` to skip it.
    fn role_of(&self, path: &str) -> Option<Role>;
    /// Shared symbol for unresolved occurrences of a name.
    fn open_symbol(&self, name: &str) -> String;
    /// Shared symbol for external references whose package is unknown.
    fn outside_symbol(&self, name: &str) -> String;
    /// Whether an open reference may match a unique project symbol heuristically.
    fn can_guess(&self, guess: &Guess<'_>) -> bool;
    /// Whether an external reference rules out a same-named project declaration.
    fn is_sure_of_outside(&self, written: &str) -> bool;
    /// Estimated peak bytes for admission control. The default avoids listing files.
    fn peak_memory(&self, _sizes: &mut dyn Iterator<Item = u64>) -> u64 {
        0
    }
    /// Supply `files` in path order. Pair `earlier` with the matching index and
    /// resolver version so `take` can copy prior document fields on `None`.
    ///
    /// `take` receives documents in path order. If [`Summary::is_unchanged`] is true,
    /// there are no callbacks: retain the previous index but use the returned state
    /// for the next run, since file signatures can change without changing content.
    fn update(
        &self,
        threads: usize,
        files: &[frigg_scip::File],
        read: ReadText<'_>,
        earlier: Option<&[u8]>,
        take: TakeDocument<'_>,
    ) -> io::Result<(Vec<u8>, Summary)>;
}

impl<L: Language> Resolver for L {
    fn name(&self) -> &'static str {
        L::NAME
    }

    fn version(&self) -> u64 {
        frigg_scip::version(self)
    }

    fn role_of(&self, path: &str) -> Option<Role> {
        self.role(path)
    }

    fn open_symbol(&self, name: &str) -> String {
        frigg_scip::open_symbol(self, name)
    }

    fn outside_symbol(&self, name: &str) -> String {
        frigg_scip::outside_symbol(self, name)
    }

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        Language::can_guess(self, guess)
    }

    fn is_sure_of_outside(&self, written: &str) -> bool {
        Language::is_sure_of_outside(self, written)
    }

    fn peak_memory(&self, sizes: &mut dyn Iterator<Item = u64>) -> u64 {
        Language::peak_memory(self, sizes)
    }

    fn update(
        &self,
        threads: usize,
        files: &[frigg_scip::File],
        read: ReadText<'_>,
        earlier: Option<&[u8]>,
        take: TakeDocument<'_>,
    ) -> io::Result<(Vec<u8>, Summary)> {
        let encode = |document| encode(L::NAME, &document);
        frigg_scip::update(self, threads, files, read, earlier, encode, take)
    }
}

fn encode(language: &str, document: &Document) -> Vec<u8> {
    let symbol = |number: u32| document.symbols[number as usize].as_str();
    let occurrences = document.occurrences.iter();
    let occurrences = occurrences.map(|occurrence| ScipOccurrence {
        symbol: symbol(occurrence.symbol),
        range: ScipRange {
            start_line: occurrence.place.start_line,
            start_column: occurrence.place.start_column,
            end_line: occurrence.place.end_line,
            end_column: occurrence.place.end_column,
        },
        symbol_roles: match occurrence.is_definition {
            true => SCIP_SYMBOL_ROLE_DEFINITION,
            false => 0,
        },
    });
    let occurrences = occurrences.collect::<Vec<_>>();
    let relationships = document.declarations.iter().map(|declaration| {
        let implements = declaration.implements.iter();
        let implements = implements.map(|implemented| ScipRelationship {
            symbol: symbol(*implemented),
            is_implementation: true,
            ..ScipRelationship::default()
        });
        let of_type = declaration.of_type.map(|of_type| ScipRelationship {
            symbol: symbol(of_type),
            is_type_definition: true,
            ..ScipRelationship::default()
        });
        implements.chain(of_type).collect::<Vec<_>>()
    });
    let relationships = relationships.collect::<Vec<_>>();
    // The document's string table also contains reference targets. Only declarations
    // belong in SCIP's SymbolInformation records.
    let symbols = document.declarations.iter().zip(&relationships);
    let symbols = symbols.map(|(declaration, relationships)| ScipSymbol {
        symbol: symbol(declaration.symbol),
        display_name: &declaration.name,
        kind: kind(declaration.kind),
        relationships,
    });
    let mut out = Vec::new();
    put_document(
        &mut out,
        &ScipDocument {
            language,
            relative_path: &document.path,
            occurrences: &occurrences,
            symbols: &symbols.collect::<Vec<_>>(),
        },
    );
    out
}

fn kind(kind: SymbolKind) -> ScipSymbolKind {
    match kind {
        SymbolKind::File => ScipSymbolKind::File,
        SymbolKind::Package => ScipSymbolKind::Package,
        SymbolKind::Namespace => ScipSymbolKind::Namespace,
        SymbolKind::Module => ScipSymbolKind::Module,
        SymbolKind::Class => ScipSymbolKind::Class,
        SymbolKind::Interface => ScipSymbolKind::Interface,
        SymbolKind::Trait => ScipSymbolKind::Trait,
        SymbolKind::Struct => ScipSymbolKind::Struct,
        SymbolKind::Union => ScipSymbolKind::Union,
        SymbolKind::Enum => ScipSymbolKind::Enum,
        SymbolKind::EnumMember => ScipSymbolKind::EnumMember,
        SymbolKind::Object => ScipSymbolKind::Object,
        SymbolKind::Impl => ScipSymbolKind::Instance,
        // SCIP has no jump label kind. Only labels use Unspecified in built-in Go.
        SymbolKind::Label => ScipSymbolKind::Unspecified,
        SymbolKind::Field => ScipSymbolKind::Field,
        SymbolKind::Property => ScipSymbolKind::Property,
        SymbolKind::Getter => ScipSymbolKind::Getter,
        SymbolKind::Setter => ScipSymbolKind::Setter,
        SymbolKind::Function => ScipSymbolKind::Function,
        SymbolKind::Constructor => ScipSymbolKind::Constructor,
        SymbolKind::Method => ScipSymbolKind::Method,
        SymbolKind::StaticMethod => ScipSymbolKind::StaticMethod,
        SymbolKind::Macro => ScipSymbolKind::Macro,
        SymbolKind::Constant => ScipSymbolKind::Constant,
        SymbolKind::Variable => ScipSymbolKind::Variable,
        SymbolKind::StaticVariable => ScipSymbolKind::StaticVariable,
        SymbolKind::Parameter => ScipSymbolKind::Parameter,
        SymbolKind::Type => ScipSymbolKind::Type,
        SymbolKind::TypeAlias => ScipSymbolKind::TypeAlias,
        SymbolKind::AssociatedType => ScipSymbolKind::AssociatedType,
        SymbolKind::TypeParameter => ScipSymbolKind::TypeParameter,
    }
}
