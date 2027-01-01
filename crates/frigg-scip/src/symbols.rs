//! Stable declaration keys and bounded SCIP symbol formatting.

use std::fmt::Write;

use rustc_hash::FxHashMap;

use crate::stored::{Mixer, Name};
use crate::{In, Out, Stored, Written};

/// Prefix for Frigg-generated global symbols.
pub const SYMBOL_PREFIX: &str = "frigg ";

/// Unresolved reference prefix, followed by the language identifier.
pub const OPEN_PREFIX: &str = "frigg open ";

/// External reference prefix, followed by the language identifier.
pub const OUTSIDE_PREFIX: &str = "frigg outside ";

/// Limit repeated name components before key generation and formatting.
const MAX_NAME: usize = 200;
/// Descriptor length threshold for abbreviating enclosing scopes, not a hard byte cap.
const MAX_SYMBOL: usize = 1_000;

/// Declaration identity derived from scope, descriptor and duplicate ordinal, not source offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(u64);

impl Key {
    /// Stable numeric input for [`Mixer`].
    pub fn number(self) -> u64 {
        self.0
    }
}

impl Written for Key {
    fn write(&self, out: &mut Out) {
        Name(self.0).write(out);
    }
}

impl Stored for Key {
    fn read(from: &mut In<'_>) -> Option<Self> {
        Name::read(from).map(|name| Self(name.0))
    }
}

/// SCIP descriptor syntax for a symbol component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Suffix {
    /// `name/`: modules, packages, files.
    Namespace,
    /// `name#`: everything that has members.
    Type,
    /// `name.`: variables, constants, fields.
    Term,
    /// `name().`: functions and methods.
    Method,
    /// `name!`
    Macro,
    /// `[name]`
    TypeParameter,
    /// `(name)`
    Parameter,
    /// `name:`
    Meta,
}

#[derive(Debug)]
struct Entry {
    /// `None` for a package.
    around: Option<Key>,
    /// One escaped component, or the complete prefix for a package.
    descriptor: Box<str>,
}

/// Project symbol table. Omit package versions from names to avoid invalidating
/// every document on a version bump. Names are truncated at a UTF-8 boundary before
/// interning, so longer names may share a prefix and key.
///
/// Start at a package. The parent passed to [`Self::add`] or [`Self::share`] must
/// already exist in this table so the writer can follow the scope chain when
/// formatting a [`Key`].
#[derive(Debug)]
pub struct Symbols {
    language: &'static str,
    entries: FxHashMap<Key, Entry>,
    /// Duplicate counts keyed by the first declaration.
    repeated: FxHashMap<Key, u32>,
}

/// Groups unresolved references by [`crate::Language::open_name`], not by target.
pub fn open_symbol<L: crate::Language>(language: &L, name: &str) -> String {
    undeclared_symbol(OPEN_PREFIX, language, name)
}

/// A separate SCIP version component keeps implementation gaps out of reference counts.
/// Fingerprint the full target symbol so namesakes and build variants remain independent.
pub fn open_implementation_symbol(language: &str, target: &str) -> String {
    format!("{OPEN_PREFIX}{language} impl {:016x}.", Name::of(target).0)
}

/// A scoped candidate for an open name, distinct from a reference to the target.
pub fn open_candidate_symbol(language: &str, target: &str) -> String {
    format!("{OPEN_PREFIX}{language} guess {:016x}.", Name::of(target).0)
}

/// A stored callback can have hidden users. The store itself is not a possible call.
pub fn escape_symbol(language: &str, target: &str) -> String {
    format!(
        "{OPEN_PREFIX}{language} escape {:016x}.",
        Name::of(target).0
    )
}

/// Marks a name as external without implying that equal spellings share a target.
pub fn outside_symbol<L: crate::Language>(language: &L, name: &str) -> String {
    undeclared_symbol(OUTSIDE_PREFIX, language, name)
}

/// Package-qualified identity for grouping external uses.
pub(crate) fn symbol_in_package(language: &str, package: &str, name: Option<&str>) -> String {
    let mut symbol = format!("{OUTSIDE_PREFIX}{language} . ");
    write_name(&mut symbol, shortened(package), 0);
    symbol.push('/');
    if let Some(name) = name {
        write_name(&mut symbol, shortened(name), 0);
        symbol.push('.');
    }
    symbol
}

fn undeclared_symbol<L: crate::Language>(prefix: &str, language: &L, name: &str) -> String {
    let normalized = language.open_name(name);
    let name = shortened(&normalized);
    let mut symbol = String::with_capacity(prefix.len() + L::NAME.len() + 4 + name.len());
    symbol.push_str(prefix);
    symbol.push_str(L::NAME);
    symbol.push_str(" . ");
    write_name(&mut symbol, name, 0);
    symbol.push('.');
    symbol
}

/// Fallback for a file without a module definition.
pub(crate) fn file_symbol(language: &str, path: &str) -> String {
    let mut symbol = format!("{SYMBOL_PREFIX}{language} . . ");
    write_name(&mut symbol, path, 0);
    symbol.push('/');
    symbol
}

fn shortened(name: &str) -> &str {
    &name[..name.floor_char_boundary(MAX_NAME)]
}

fn write_name(out: &mut String, name: &str, position: u32) {
    let is_plain =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'+' | b'-');
    if position == 0 && !name.is_empty() && name.bytes().all(is_plain) {
        return out.push_str(name);
    }
    out.push('`');
    for part in name.split_inclusive('`') {
        out.push_str(part);
        if part.ends_with('`') {
            out.push('`');
        }
    }
    if position > 0 {
        let _ = write!(out, "[{position}]");
    }
    out.push('`');
}

impl Suffix {
    fn descriptor(self, name: &str, position: u32) -> String {
        let (before, after) = match self {
            Self::Namespace => ("", "/"),
            Self::Type => ("", "#"),
            Self::Term => ("", "."),
            Self::Method => ("", "()."),
            Self::Macro => ("", "!"),
            Self::TypeParameter => ("[", "]"),
            Self::Parameter => ("(", ")"),
            Self::Meta => ("", ":"),
        };
        let mut out = String::with_capacity(before.len() + name.len() + after.len());
        if self == Self::Method && position != 0 {
            write_name(&mut out, name, 0);
            let _ = write!(out, "(+{position}).");
        } else {
            out.push_str(before);
            write_name(&mut out, name, position);
            out.push_str(after);
        }
        out
    }
}

impl Symbols {
    pub(crate) fn new(language: &'static str) -> Self {
        Self {
            language,
            entries: FxHashMap::default(),
            repeated: FxHashMap::default(),
        }
    }

    /// Root scope for project symbols. Use an empty name for the anonymous package.
    pub fn package(&mut self, name: &str) -> Key {
        self.insert(None, Suffix::Namespace, name, 0, false)
    }

    /// Root scope for external declarations, including bundled libraries. References
    /// to its members retain their identity without implying a project definition.
    pub fn outside_package(&mut self, name: &str) -> Key {
        self.insert(None, Suffix::Namespace, name, 0, true)
    }

    /// Allocates a distinct key for each duplicate. Insert in path and source order
    /// to keep duplicate ordinals stable.
    pub fn add(&mut self, around: Key, suffix: Suffix, name: &str) -> Key {
        let count = self.entries.len();
        let first = self.share(around, suffix, name);
        if self.entries.len() > count {
            return first;
        }
        let repeated = self.repeated.entry(first).or_default();
        *repeated += 1;
        let position = *repeated;
        self.insert(Some(around), suffix, name, position, false)
    }

    /// Reuses the first key for a scope, suffix and name, e.g. a split namespace.
    pub fn share(&mut self, around: Key, suffix: Suffix, name: &str) -> Key {
        debug_assert!(self.entries.contains_key(&around), "{name} is in nothing");
        self.insert(Some(around), suffix, name, 0, false)
    }

    fn insert(
        &mut self,
        around: Option<Key>,
        suffix: Suffix,
        name: &str,
        position: u32,
        outside: bool,
    ) -> Key {
        let name = shortened(name);
        let mut mixer = Mixer::new(around.map_or(0, Key::number));
        mixer.number(around.map_or(0, |_| suffix as u64 + 1));
        mixer.number(u64::from(outside));
        mixer.number(u64::from(position));
        mixer.bytes(name.as_bytes());
        let key = Key(mixer.finish());
        self.entries.entry(key).or_insert_with(|| {
            let descriptor = if around.is_some() {
                suffix.descriptor(name, position)
            } else if outside {
                symbol_in_package(self.language, name, None)
            } else {
                let name = if name.is_empty() { "." } else { name };
                format!(
                    "{SYMBOL_PREFIX}{} {} . ",
                    self.language,
                    name.replace(' ', "  ")
                )
            };
            Entry {
                around,
                descriptor: descriptor.into_boxed_str(),
            }
        });
        key
    }

    pub(crate) fn text(&self, key: Key) -> Option<String> {
        let mut parts = Vec::new();
        let mut length = 0;
        let mut at = key;
        let mut text = loop {
            let entry = self.entries.get(&at)?;
            let Some(around) = entry.around else {
                let mut text = String::with_capacity(entry.descriptor.len() + length);
                text.push_str(&entry.descriptor);
                break text;
            };
            if length > MAX_SYMBOL {
                // Keep the omitted scope's key to distinguish identical inner descriptors.
                break format!("{SYMBOL_PREFIX}{} . . `...{:x}`/", self.language, at.0);
            }
            length += entry.descriptor.len();
            parts.push(entry.descriptor.as_ref());
            at = around;
        };
        text.extend(parts.into_iter().rev());
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_say_where_something_is() {
        let mut symbols = Symbols::new("go");
        let package = symbols.package("example.com/two words");
        let file = symbols.share(package, Suffix::Namespace, "server");
        let ty = symbols.add(file, Suffix::Type, "Handler");
        let method = symbols.add(ty, Suffix::Method, "Serve");
        let again = symbols.add(ty, Suffix::Method, "Serve");
        let quoted = symbols.add(ty, Suffix::Term, "a`b");
        let quoted_again = symbols.add(ty, Suffix::Term, "a`b");
        let parameter = symbols.add(again, Suffix::TypeParameter, "T");
        let text = |key| symbols.text(key).expect("it was added");
        let start = "frigg go example.com/two  words . server/";
        assert_eq!(text(package), "frigg go example.com/two  words . ");
        assert_eq!(text(method), format!("{start}Handler#Serve()."));
        assert_eq!(text(again), format!("{start}Handler#Serve(+1)."));
        assert_eq!(text(quoted), format!("{start}Handler#`a``b`."));
        assert_eq!(text(quoted_again), format!("{start}Handler#`a``b[1]`."));
        assert_eq!(text(parameter), format!("{start}Handler#Serve(+1).[T]"));
        assert_eq!(symbols.share(package, Suffix::Namespace, "server"), file);

        let none = symbols.package("");
        assert_eq!(symbols.text(none).as_deref(), Some("frigg go . . "));

        let outside = symbols.outside_package("net/http");
        let handler = symbols.add(outside, Suffix::Type, "Handler");
        let start = "frigg outside go . `net/http`/";
        assert_eq!(symbols.text(outside).as_deref(), Some(start));
        assert_eq!(symbols.text(handler), Some(format!("{start}Handler#")));
        assert_ne!(symbols.package("net/http"), outside);
        assert_eq!(symbol_in_package("go", "net/http", None), start);
        let name = symbol_in_package("go", "net/http", Some("Handler"));
        assert_eq!(name, format!("{start}Handler."));
    }

    #[test]
    fn many_deep_and_long_names_stay_small() {
        let long = "ä".repeat(100_000);
        let mut symbols = Symbols::new("go");
        let package = symbols.package(&long);
        let mut at = package;
        let mut longest = 0;
        for _ in 0..100_000 {
            at = symbols.add(at, Suffix::Type, &long);
            longest = longest.max(symbols.text(at).map_or(0, |text| text.len()));
            symbols.add(package, Suffix::Term, "same");
        }
        assert!(longest < 2 * MAX_SYMBOL, "{longest}");
        let one = symbols.add(at, Suffix::Term, "x");
        let around = symbols.add(at, Suffix::Type, &long);
        let other = symbols.add(around, Suffix::Term, "x");
        assert_ne!(symbols.text(one), symbols.text(other));
        let last = symbols.add(package, Suffix::Term, "same");
        let last = symbols.text(last).unwrap_or_default();
        assert!(last.ends_with(" . `same[100000]`."), "{last}");
    }
}
