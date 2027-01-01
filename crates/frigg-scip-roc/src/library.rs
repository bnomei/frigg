//! Built-in Roc types and methods from the bundled `library.roc` declarations.

use std::sync::LazyLock;

use rustc_hash::FxHashSet;

/// Synthetic path for the built-in module.
pub(crate) const PLACE: &str = "$builtin/Builtin.roc";

// The legacy Result spelling must unify with the Try expected by `?`.
pub(crate) const FILES: &[(&str, &str)] = &[(
    PLACE,
    concat!(
        include_str!("library.roc"),
        "\nResult(ok, err) : Try(ok, err)\n"
    ),
)];

/// Top-level declarations unavailable under their own names in user code.
pub(crate) const HIDDEN: &[&str] = &[
    "Num",
    "ScannedJsonString",
    "StrUtf16Problem",
    "StrUtf32Problem",
    "StrUtf8Problem",
];

/// A whole-word match anywhere in the built-ins rules out guessing a project symbol.
pub(crate) fn mentions(name: &str) -> bool {
    static WORDS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
        let ends = |c: char| !c.is_alphanumeric() && c != '_' && c != '!';
        let texts = FILES.iter();
        texts.flat_map(|(_, text)| text.split(ends)).collect()
    });
    WORDS.contains(name)
}
