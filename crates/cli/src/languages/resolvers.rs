//! CLI registry of built-in SCIP resolvers by generator language and symbol prefix.

use frigg_scip::{OUTSIDE_PREFIX, SYMBOL_PREFIX};
pub(crate) use frigg_scip_codec::{ReadText, Resolver};

use super::SymbolLanguage;

#[cfg(test)]
#[path = "../../../frigg-scip/tests/toy/language.rs"]
mod toy;

/// The registry key selects a generator, not every language it indexes. The JVM
/// resolver is registered under Kotlin but also handles Java. At most one resolver
/// may claim a given path as source.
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
    (SymbolLanguage::Blood, &frigg_scip_blood::Blood),
    (SymbolLanguage::Rattle, &frigg_scip_rattle::Rattle),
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
