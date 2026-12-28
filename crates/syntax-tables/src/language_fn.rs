//! Grammar crates export their grammars as [`LanguageFn`] constants such as `LANGUAGE`.

use crate::LanguageTables;

/// A wrapper around a safe Rust function that returns a grammar's tables. The
/// grammar crate decodes the tables on first use. The equivalent `LanguageFn` in
/// tree-sitter-language wraps a C function that returns a raw pointer.
///
/// To convert a grammar crate's `LANGUAGE` constant to the runtime's `Language`,
/// use `Language::new(LANGUAGE)` or `LANGUAGE.into()`.
#[derive(Clone, Copy)]
pub struct LanguageFn(fn() -> &'static LanguageTables);

impl LanguageFn {
    /// Wraps a function that returns a grammar's tables.
    pub const fn from_fn(f: fn() -> &'static LanguageTables) -> Self {
        Self(f)
    }

    /// Calls the wrapped function to get the grammar's tables.
    #[must_use]
    pub fn tables(self) -> &'static LanguageTables {
        (self.0)()
    }
}
