//! Maps source languages and SCIP symbol prefixes to the installed built-in resolvers.

use frigg_scip::{OUTSIDE_PREFIX, SYMBOL_PREFIX};
pub(crate) use frigg_scip_codec::{ReadText, Resolver, TakeDocument};

use super::SymbolLanguage;

#[cfg(test)]
#[path = "../../../frigg-scip/tests/toy/language.rs"]
mod toy;

/// Built-in resolvers replace external tools or serve as standalone index generators.
/// At most one resolver may claim a file as source.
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
    // The test resolver needs a language without a production resolver or generator.
    #[cfg(test)]
    (SymbolLanguage::Blade, &toy::Toy),
];

pub(crate) fn resolver_for(language: SymbolLanguage) -> Option<&'static dyn Resolver> {
    let mut resolvers = RESOLVERS.iter();
    let (_, resolver) = resolvers.find(|(own, _)| *own == language)?;
    Some(*resolver)
}

/// Identifies the resolver from a built-in declaration symbol prefix.
pub(crate) fn resolver_of_symbol(symbol: &str) -> Option<&'static dyn Resolver> {
    let (name, _) = symbol.strip_prefix(SYMBOL_PREFIX)?.split_once(' ')?;
    resolver_named(name)
}

/// Identifies the resolver from a built-in external reference prefix.
pub(crate) fn resolver_of_outside_name(symbol: &str) -> Option<&'static dyn Resolver> {
    let (name, _) = symbol.strip_prefix(OUTSIDE_PREFIX)?.split_once(' ')?;
    resolver_named(name)
}

pub(crate) fn resolver_named(name: &str) -> Option<&'static dyn Resolver> {
    let mut resolvers = RESOLVERS.iter().map(|(_, resolver)| *resolver);
    resolvers.find(|resolver| resolver.name() == name)
}
