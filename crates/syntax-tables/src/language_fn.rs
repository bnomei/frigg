//! Grammar crates export their grammars as [`LanguageFn`] constants such as `LANGUAGE`.

use crate::LanguageTables;

/// Safe Rust counterpart to `tree-sitter-language`'s C function pointer. Grammar crates
/// decode their tables on first use through `Language::new(LANGUAGE)` or `LANGUAGE.into()`.
#[derive(Clone, Copy)]
pub struct LanguageFn(fn() -> &'static LanguageTables);

impl LanguageFn {
    /// Defines a grammar constant without initializing its tables. Return the
    /// same tables on every call: the runtime uses their address as grammar identity.
    pub const fn from_fn(f: fn() -> &'static LanguageTables) -> Self {
        Self(f)
    }

    /// Calls the grammar's provider, which owns any lazy initialization and caching.
    #[must_use]
    pub fn tables(self) -> &'static LanguageTables {
        (self.0)()
    }
}
