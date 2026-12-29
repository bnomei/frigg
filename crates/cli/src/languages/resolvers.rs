//! The languages whose names Frigg resolves itself, so that navigation in them is precise without an
//! external tool.
//!
//! To add one, implement [`Language`] in a crate of its own and list it in [`RESOLVERS`]. The rest
//! of Frigg finds it there: it makes an index of every repository with such files, writes it again
//! when they change, and reads it for navigation.

use std::io;

use frigg_scip::{
    Document, Guess, Language, OUTSIDE_PREFIX, Role, SYMBOL_PREFIX, Summary, SymbolKind,
};

use super::SymbolLanguage;
use crate::graph::scip::{
    ScipDocument, ScipOccurrence, ScipRange, ScipRelationship, ScipSymbol, ScipSymbolKind,
    put_document,
};

#[cfg(test)]
#[path = "../../../frigg-scip/tests/toy/language.rs"]
mod toy;

const SCIP_SYMBOL_ROLE_DEFINITION: u32 = 1;

/// Every resolver with a language that it is for.
///
/// If there is a generator for that language that runs an external tool, Frigg stands in for the
/// tool. Otherwise the resolver is the generator. No file can be a source for two of them.
pub(crate) const RESOLVERS: &[(SymbolLanguage, &dyn Resolver)] = &[
    (SymbolLanguage::Rust, &frigg_scip_rust::Rust),
    (SymbolLanguage::Go, &frigg_scip_go::Go),
    (
        SymbolLanguage::TypeScript,
        &frigg_scip_typescript::TypeScript,
    ),
    (SymbolLanguage::Kotlin, &frigg_scip_jvm::Jvm),
    (SymbolLanguage::Lua, &frigg_scip_lua::Lua),
    (SymbolLanguage::Goose, &frigg_scip_goose::Goose),
    (SymbolLanguage::Roc, &frigg_scip_roc::Roc),
    (SymbolLanguage::Nim, &frigg_scip_nim::Nim),
    (SymbolLanguage::Php, &frigg_scip_php::Php),
    (SymbolLanguage::Python, &frigg_scip_python::Python),
    (SymbolLanguage::Blood, &super::blood::Blood),
    // Any language without a resolver and a generator would do.
    #[cfg(test)]
    (SymbolLanguage::Blade, &toy::Toy),
];

pub(crate) type ReadText<'a> = &'a (dyn Fn(&str) -> Option<String> + Sync);
pub(crate) type TakeDocument<'a> =
    &'a mut (dyn FnMut(&str, Option<Vec<u8>>) -> io::Result<()> + Send);

/// A [`Language`] without its types, so that all of them can be in one list.
pub(crate) trait Resolver: Sync {
    /// The second word of its symbols, and the name of the directory of its indexes.
    fn name(&self) -> &'static str;
    /// Another number means that the same files can give other results.
    fn version(&self) -> u64;
    fn role_of(&self, path: &str) -> Option<Role>;
    /// The symbol of all places where a name is left open.
    fn open_symbol(&self, name: &str) -> String;
    /// The symbol of all places where a name is from outside, and nobody knows of which package.
    fn outside_symbol(&self, name: &str) -> String;
    /// See [`Language::can_guess`].
    fn can_guess(&self, guess: &Guess<'_>) -> bool;
    /// See [`Language::is_sure_of_outside`].
    fn is_sure_of_outside(&self, written: &str) -> bool;
    /// See [`Language::peak_memory`].
    fn peak_memory(&self, _sizes: &mut dyn Iterator<Item = u64>) -> u64 {
        0
    }
    /// Does what [`frigg_scip::update`] does, with documents as a SCIP file has them.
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

pub(crate) fn resolver_for(language: SymbolLanguage) -> Option<&'static dyn Resolver> {
    let mut resolvers = RESOLVERS.iter();
    let (_, resolver) = resolvers.find(|(own, _)| *own == language)?;
    Some(*resolver)
}

/// The resolver that names a declaration like this.
pub(crate) fn resolver_of_symbol(symbol: &str) -> Option<&'static dyn Resolver> {
    let (name, _) = symbol.strip_prefix(SYMBOL_PREFIX)?.split_once(' ')?;
    resolver_named(name)
}

/// The resolver that says that a name is from outside of the repository.
pub(crate) fn resolver_of_outside_name(symbol: &str) -> Option<&'static dyn Resolver> {
    let (name, _) = symbol.strip_prefix(OUTSIDE_PREFIX)?.split_once(' ')?;
    resolver_named(name)
}

pub(crate) fn resolver_named(name: &str) -> Option<&'static dyn Resolver> {
    let mut resolvers = RESOLVERS.iter().map(|(_, resolver)| *resolver);
    resolvers.find(|resolver| resolver.name() == name)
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
        SymbolKind::TypeAlias => ScipSymbolKind::TypeAlias,
        SymbolKind::AssociatedType => ScipSymbolKind::AssociatedType,
        SymbolKind::TypeParameter => ScipSymbolKind::TypeParameter,
    }
}
