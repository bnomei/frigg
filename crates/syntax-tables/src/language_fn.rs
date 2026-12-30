//! Grammar crates export their grammars as [`LanguageFn`] constants such as `LANGUAGE`.

use crate::LanguageTables;

/// Safe Rust counterpart to `tree-sitter-language`'s C function pointer. Grammar crates
/// decode their tables on first use through `Language::new(LANGUAGE)` or `LANGUAGE.into()`.
#[derive(Clone, Copy)]
pub struct LanguageFn(fn() -> &'static LanguageTables);

impl LanguageFn {
    /// Defines a grammar constant without initializing its tables.
    pub const fn from_fn(f: fn() -> &'static LanguageTables) -> Self {
        Self(f)
    }

    /// Returns the grammar's process-wide tables.
    #[must_use]
    pub fn tables(self) -> &'static LanguageTables {
        (self.0)()
    }
}
