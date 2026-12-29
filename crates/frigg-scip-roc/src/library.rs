//! The types that come with Roc, as `library.roc` has them.

use std::sync::LazyLock;

use rustc_hash::FxHashSet;

/// The path of the file. No file of a repository is called like this.
pub(crate) const PLACE: &str = "$builtin/Builtin.roc";

pub(crate) const FILES: &[(&str, &str)] = &[(PLACE, include_str!("library.roc"))];

/// Types at the top of the file that code can only use under another name, or not at all.
pub(crate) const HIDDEN: &[&str] = &[
    "Num",
    "ScannedJsonString",
    "StrUtf16Problem",
    "StrUtf32Problem",
    "StrUtf8Problem",
];

/// Whether the library has this word anywhere.
pub(crate) fn mentions(name: &str) -> bool {
    static WORDS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
        let ends = |c: char| !c.is_alphanumeric() && c != '_' && c != '!';
        let texts = FILES.iter();
        texts.flat_map(|(_, text)| text.split(ends)).collect()
    });
    WORDS.contains(name)
}
