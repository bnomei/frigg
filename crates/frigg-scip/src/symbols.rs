//! Names for everything that the files of a project declare.

use std::fmt::Write;

use rustc_hash::FxHashMap;

use crate::stored::{Mixer, Name};
use crate::{In, Out, Stored, Written};

/// What the symbols of all indexes that Frigg makes itself start with.
pub const SYMBOL_PREFIX: &str = "frigg ";

/// What the symbols of open places start with, in all these indexes. The name of the language
/// follows.
pub const OPEN_PREFIX: &str = "frigg open ";

/// What the symbols of names that nothing in the project declares start with, in all these indexes.
/// The name of the language follows.
pub const OUTSIDE_PREFIX: &str = "frigg outside ";

/// Longer names would make symbols that nobody can read, and many symbols can repeat them.
const MAX_NAME: usize = 200;
/// The longest symbol, more or less.
const MAX_SYMBOL: usize = 1_000;

/// Something that a file of the project declares.
///
/// It stands for the symbol, so it is the same in every run, and it says nothing about where the
/// declaration is or what comes before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(u64);

impl Key {
    /// For a [`Mixer`].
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

/// What the last part of a symbol is, in the words of the SCIP schema.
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
    /// Whether this is a package that does not belong to the project.
    is_outside: bool,
    suffix: Suffix,
    /// How many others with the same name come before this one.
    position: u32,
    name: Box<str>,
}

/// The symbols of a project.
///
/// They look like `frigg go example.com/app . server/Handler#Serve().`. Leave the version of a
/// package out: a new version is no reason to write every file again.
#[derive(Debug)]
pub struct Symbols {
    language: &'static str,
    entries: FxHashMap<Key, Entry>,
    /// How many more there are with the name of an entry.
    repeated: FxHashMap<Key, u32>,
}

/// The symbol of all places where this name could mean something in the project, but where it is
/// not certain what. See [`Language::open_name`](crate::Language::open_name).
pub fn open_symbol<L: crate::Language>(language: &L, name: &str) -> String {
    undeclared_symbol(OPEN_PREFIX, language, name)
}

/// The symbol of all places where this name cannot mean anything in the project.
///
/// They do not mean the same thing. It says nothing about where the name comes from.
pub fn outside_symbol<L: crate::Language>(language: &L, name: &str) -> String {
    undeclared_symbol(OUTSIDE_PREFIX, language, name)
}

/// The symbol of a package that does not belong to the project, or of a name in it. All places
/// with this symbol mean the same thing.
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
    let mut symbol = format!("{prefix}{} . ", L::NAME);
    write_name(&mut symbol, shortened(&language.open_name(name)), 0);
    symbol.push('.');
    symbol
}

/// The symbol of a file that is no module.
pub(crate) fn file_symbol(language: &str, path: &str) -> String {
    let mut symbol = format!("{SYMBOL_PREFIX}{language} . . ");
    write_name(&mut symbol, path, 0);
    symbol.push('/');
    symbol
}

fn shortened(name: &str) -> &str {
    &name[..name.floor_char_boundary(MAX_NAME)]
}

/// Appends a name as SCIP writes it.
fn write_name(out: &mut String, name: &str, position: u32) {
    let is_plain =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'+' | b'-');
    if position == 0 && !name.is_empty() && name.bytes().all(is_plain) {
        return out.push_str(name);
    }
    out.push('`');
    out.push_str(&name.replace('`', "``"));
    if position > 0 {
        let _ = write!(out, "[{position}]");
    }
    out.push('`');
}

impl Entry {
    fn key(&self) -> Key {
        let mut mixer = Mixer::new(self.around.map_or(0, |around| around.0));
        mixer.number(self.around.map_or(0, |_| self.suffix as u64 + 1));
        mixer.number(u64::from(self.is_outside));
        mixer.number(u64::from(self.position));
        mixer.bytes(self.name.as_bytes());
        Key(mixer.finish())
    }

    fn descriptor(&self) -> String {
        let mut out = String::new();
        let mut name = |before: &str, position: u32, after: &str| {
            out.push_str(before);
            write_name(&mut out, &self.name, position);
            out.push_str(after);
        };
        match self.suffix {
            Suffix::Namespace => name("", self.position, "/"),
            Suffix::Type => name("", self.position, "#"),
            Suffix::Term => name("", self.position, "."),
            Suffix::Method if self.position == 0 => name("", 0, "()."),
            Suffix::Method => name("", 0, &format!("(+{}).", self.position)),
            Suffix::Macro => name("", self.position, "!"),
            Suffix::TypeParameter => name("[", self.position, "]"),
            Suffix::Parameter => name("(", self.position, ")"),
            Suffix::Meta => name("", self.position, ":"),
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

    /// The package with a name, which is empty if there is none. Everything else is in a package.
    pub fn package(&mut self, name: &str) -> Key {
        self.insert(None, Suffix::Namespace, name, 0)
    }

    /// A package that does not belong to the project, such as one of the standard library. A file
    /// can [refer](crate::Writer::refer) to what is in it, and Frigg lists such places as uses of the
    /// same thing. It tells the user that the project does not declare it.
    pub fn outside_package(&mut self, name: &str) -> Key {
        let entry = Entry {
            around: None,
            is_outside: true,
            suffix: Suffix::Namespace,
            position: 0,
            name: shortened(name).into(),
        };
        self.add_entry(entry)
    }

    /// Something new. Another one with the same name gets another symbol, so add what the project
    /// declares in an order that does not change without need: by file, and then as written.
    pub fn add(&mut self, around: Key, suffix: Suffix, name: &str) -> Key {
        let count = self.entries.len();
        let first = self.share(around, suffix, name);
        if self.entries.len() > count {
            return first;
        }
        let repeated = self.repeated.entry(first).or_default();
        *repeated += 1;
        let position = *repeated;
        self.insert(Some(around), suffix, name, position)
    }

    /// Something that several places declare together, such as a namespace. The same names always
    /// lead to the same key.
    pub fn share(&mut self, around: Key, suffix: Suffix, name: &str) -> Key {
        debug_assert!(self.entries.contains_key(&around), "{name} is in nothing");
        self.insert(Some(around), suffix, name, 0)
    }

    fn insert(&mut self, around: Option<Key>, suffix: Suffix, name: &str, position: u32) -> Key {
        self.add_entry(Entry {
            around,
            is_outside: false,
            suffix,
            position,
            name: shortened(name).into(),
        })
    }

    fn add_entry(&mut self, entry: Entry) -> Key {
        let key = entry.key();
        self.entries.entry(key).or_insert(entry);
        key
    }

    /// The symbol as it is written into an index.
    pub(crate) fn text(&self, key: Key) -> Option<String> {
        let mut parts = Vec::new();
        let mut length = 0;
        let mut at = key;
        let mut text = loop {
            let entry = self.entries.get(&at)?;
            let Some(around) = entry.around else {
                if entry.is_outside {
                    break symbol_in_package(self.language, &entry.name, None);
                }
                let name = match &*entry.name {
                    "" => ".",
                    name => &name.replace(' ', "  "),
                };
                break format!("{SYMBOL_PREFIX}{} {name} . ", self.language);
            };
            if length > MAX_SYMBOL {
                // A number stands for the rest. Names can be nested as deep as the code likes.
                break format!("{SYMBOL_PREFIX}{} . . `...{:x}`/", self.language, at.0);
            }
            let part = entry.descriptor();
            length += part.len();
            parts.push(part);
            at = around;
        };
        parts.iter().rev().for_each(|part| text.push_str(part));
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

    /// The code decides how often a name is repeated and how deep and long names are.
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
        // What is left out still tells symbols apart.
        let one = symbols.add(at, Suffix::Term, "x");
        let around = symbols.add(at, Suffix::Type, &long);
        let other = symbols.add(around, Suffix::Term, "x");
        assert_ne!(symbols.text(one), symbols.text(other));
        let last = symbols.add(package, Suffix::Term, "same");
        let last = symbols.text(last).unwrap_or_default();
        assert!(last.ends_with(" . `same[100000]`."), "{last}");
    }
}
