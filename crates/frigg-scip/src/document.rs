//! What is said about a file: SCIP symbols, where they are, and what they are.

use std::fmt;
use std::ops::Range;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::symbols::{Key, Symbols, file_symbol, outside_symbol, symbol_in_package};
use crate::{Budget, Language, Name, Role, open_symbol};

/// One file. Symbols are numbers in `symbols`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    pub path: String,
    pub symbols: Vec<String>,
    /// Sorted by place. The first one defines the file itself, or its module, at its start. A
    /// [`Role::Consumer`] has none like that.
    pub occurrences: Vec<Occurrence>,
    /// Everything that the file declares.
    pub declarations: Vec<Declaration>,
}

/// Lines and columns count from zero, and columns count bytes. The end is not included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub place: Place,
    pub symbol: u32,
    pub is_definition: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub symbol: u32,
    pub name: String,
    pub kind: SymbolKind,
    /// What it extends, implements or overrides.
    pub implements: Vec<u32>,
    /// The type of a value, or the type that an impl is for.
    pub of_type: Option<u32>,
}

/// Has the names of the SCIP schema, except for `Impl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    File,
    Package,
    Namespace,
    Module,
    Class,
    Interface,
    Trait,
    Struct,
    Union,
    Enum,
    EnumMember,
    /// A single thing with members, such as `object` in Kotlin.
    Object,
    /// Members for a type that is declared elsewhere.
    Impl,
    Field,
    Property,
    Getter,
    Setter,
    Function,
    Constructor,
    /// A function that is called on a value.
    Method,
    /// A function of a type that is not.
    StaticMethod,
    Macro,
    Constant,
    Variable,
    StaticVariable,
    Parameter,
    TypeAlias,
    AssociatedType,
    TypeParameter,
}

/// An open place, and the only symbol of the project that has its name.
#[derive(Debug, Clone, Copy)]
pub struct Guess<'g> {
    /// The symbol as documents have it. Its end says what it is, see [`Suffix`](crate::Suffix).
    pub symbol: &'g str,
    pub name: &'g str,
    /// The line of the place: what comes first, the place itself, and the rest.
    pub before: &'g str,
    pub written: &'g str,
    pub after: &'g str,
}

/// What a name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// Something that other files can refer to.
    Symbol(Key),
    /// Something that only this file knows, such as a variable of a function. The file numbers
    /// them.
    Local(u32),
}

impl From<Key> for Target {
    fn from(key: Key) -> Self {
        Self::Symbol(key)
    }
}

/// What there is to say about something where it is declared.
#[derive(Debug, Clone, Copy)]
pub struct Definition<'a> {
    /// As the code writes it.
    pub name: &'a str,
    pub kind: SymbolKind,
    /// What it extends, implements or overrides, as far as the project declares it.
    pub implements: &'a [Key],
    /// The type of a value, or the type that an impl is for, if the project declares it.
    pub of_type: Option<Key>,
}

impl<'a> Definition<'a> {
    pub fn new(name: &'a str, kind: SymbolKind) -> Self {
        Self {
            name,
            kind,
            implements: &[],
            of_type: None,
        }
    }
}

/// Collects what is said about a file, in any order. Places are byte offsets in the text.
///
/// Every name in the file is one of three: it [refers](Self::refer) to something in the project,
/// it means something from [outside](Self::outside), or it is [open](Self::open).
///
/// When the budget of the file is spent, nothing that was found out since can be relied on. Then
/// every further name is written as open, whatever is said about it.
///
/// The size of a document has a limit too, after which nothing is added. So write the definitions
/// before the rest.
pub struct Writer<'a, L> {
    language: &'a L,
    symbols: &'a Symbols,
    budget: &'a Budget,
    /// False if the project is not known completely. Then no link is certain.
    can_link: bool,
    role: Role,
    text: &'a str,
    /// Where lines start.
    lines: Vec<u32>,
    out: Document,
    numbers: FxHashMap<Target, u32>,
    /// The symbols of names that are open or from outside.
    open: FxHashMap<&'a str, u32>,
    outside: FxHashMap<&'a str, u32>,
    /// The symbols of packages that are outside, and of names in them.
    packages: FxHashMap<(Name, Option<Name>), u32>,
    /// How many bytes the document can still get.
    left: usize,
}

impl<'a, L: Language> Writer<'a, L> {
    pub(crate) fn new(
        language: &'a L,
        symbols: &'a Symbols,
        budget: &'a Budget,
        can_link: bool,
        (path, role): (&str, Role),
        text: &'a str,
    ) -> Self {
        let breaks = text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n');
        Self {
            language,
            symbols,
            budget,
            can_link,
            role,
            text,
            lines: std::iter::once(0)
                .chain(breaks.map(|(at, _)| at as u32 + 1))
                .collect(),
            out: Document {
                path: path.to_owned(),
                ..Document::default()
            },
            numbers: FxHashMap::default(),
            open: FxHashMap::default(),
            outside: FxHashMap::default(),
            packages: FxHashMap::default(),
            left: (64 << 10) + text.len() * 64,
        }
    }

    /// Something is declared here. A module that is the file itself is at `0..0`.
    pub fn define(&mut self, at: Range<usize>, target: impl Into<Target>, what: Definition<'_>) {
        let Some(symbol) = self.symbol(target.into()) else {
            return;
        };
        self.add(at, symbol, true);
        if !self.take(what.name.len() + size_of::<Declaration>()) {
            return;
        }
        let mut declaration = Declaration {
            symbol,
            name: what.name.to_owned(),
            kind: what.kind,
            implements: Vec::new(),
            of_type: None,
        };
        if self.is_certain() {
            let implements = what.implements.iter();
            let implements = implements.filter_map(|key| self.symbol((*key).into()));
            declaration.implements = implements.collect();
            declaration.of_type = what.of_type.and_then(|key| self.symbol(key.into()));
        }
        self.out.declarations.push(declaration);
    }

    /// The name here refers to something in the project.
    pub fn refer(&mut self, at: Range<usize>, target: impl Into<Target>) {
        if !self.is_certain() {
            return self.open(at);
        }
        if let Some(symbol) = self.symbol(target.into()) {
            self.add(at, symbol, false);
        }
    }

    /// The name here cannot mean anything that the project declares, not even a local variable.
    /// Frigg tells the user so, instead of looking for the name.
    ///
    /// Something else that is said about the same place counts instead. In `{ length }`, the key can
    /// be from outside while the value is a variable.
    pub fn outside(&mut self, at: Range<usize>) {
        if !self.is_certain() {
            return self.open(at);
        }
        let Some(name) = self.text.get(at.clone()) else {
            return;
        };
        let symbol = self.outside.get(name).copied().or_else(|| {
            let symbol = self.push(outside_symbol(self.language, name))?;
            self.outside.insert(name, symbol);
            Some(symbol)
        });
        if let Some(symbol) = symbol {
            self.add(at, symbol, false);
        }
    }

    /// Like [`Self::outside`], if it is known what the name here means: a package that is not in the
    /// project, or what it declares with this name. Frigg lists all such places together. For what the
    /// [library](Language::library) declares there is [`Symbols::outside_package`].
    pub fn outside_in(&mut self, at: Range<usize>, package: &str, name: Option<&str>) {
        if !self.is_certain() {
            return self.open(at);
        }
        let key = (Name::of(package), name.map(Name::of));
        let symbol = self.packages.get(&key).copied().or_else(|| {
            let symbol = self.push(symbol_in_package(L::NAME, package, name))?;
            self.packages.insert(key, symbol);
            Some(symbol)
        });
        if let Some(symbol) = symbol {
            self.add(at, symbol, false);
        }
    }

    /// The name here could mean something in the project, but it is not certain what.
    pub fn open(&mut self, at: Range<usize>) {
        let Some(name) = self.text.get(at.clone()) else {
            return;
        };
        let symbol = self.open.get(name).copied().or_else(|| {
            let symbol = self.push(open_symbol(self.language, name))?;
            self.open.insert(name, symbol);
            Some(symbol)
        });
        if let Some(symbol) = symbol {
            self.add(at, symbol, false);
        }
    }

    /// The place could mean something with this name, which the text writes in another way, such as
    /// `<user-card>` for `UserCard`.
    pub fn open_as(&mut self, at: Range<usize>, name: &str) {
        let known = self.open.get(name).copied();
        let symbol = known.or_else(|| self.push(open_symbol(self.language, name)));
        if let Some(symbol) = symbol {
            self.add(at, symbol, false);
        }
    }

    fn is_certain(&self) -> bool {
        self.can_link && !self.budget.is_spent()
    }

    fn take(&mut self, bytes: usize) -> bool {
        // Nothing that comes later can be added, even if it is smaller.
        self.left = self.left.saturating_sub(bytes);
        self.left > 0
    }

    pub(crate) fn is_full(&self) -> bool {
        self.left == 0
    }

    fn symbol(&mut self, target: Target) -> Option<u32> {
        if let Some(number) = self.numbers.get(&target) {
            return Some(*number);
        }
        let symbol = match target {
            Target::Symbol(key) => self.symbols.text(key)?,
            Target::Local(number) => format!("local {number}"),
        };
        let number = self.push(symbol)?;
        self.numbers.insert(target, number);
        Some(number)
    }

    fn push(&mut self, symbol: String) -> Option<u32> {
        if !self.take(symbol.len() + size_of::<String>()) {
            return None;
        }
        self.out.symbols.push(symbol);
        Some(self.out.symbols.len() as u32 - 1)
    }

    fn add(&mut self, at: Range<usize>, symbol: u32, is_definition: bool) {
        let is_in_text = at.start <= at.end && at.end <= self.text.len();
        debug_assert!(is_in_text, "{at:?} is not in {}", self.out.path);
        if !is_in_text || !self.take(size_of::<Occurrence>()) {
            return;
        }
        let (start_line, start_column) = self.position(at.start);
        let (end_line, end_column) = self.position(at.end);
        self.out.occurrences.push(Occurrence {
            place: Place {
                start_line,
                start_column,
                end_line,
                end_column,
            },
            symbol,
            is_definition,
        });
    }

    fn position(&self, at: usize) -> (u32, u32) {
        let at = at as u32;
        let line = self.lines.partition_point(|start| *start <= at) - 1;
        (line as u32, at - self.lines[line])
    }

    /// Drops the mark of names from outside at places that also have another meaning.
    fn drop_outside(&mut self) {
        if self.outside.is_empty() {
            return;
        }
        let outside = self.outside.values().copied().collect::<FxHashSet<_>>();
        let is_outside = |one: &Occurrence| outside.contains(&one.symbol);
        let all = &mut self.out.occurrences;
        let (mut kept, mut start) = (0, 0);
        while start < all.len() {
            let same = all[start..].iter();
            let count = same.take_while(|one| one.place == all[start].place).count();
            let same = start..start + count;
            let has_other = all[same.clone()].iter().any(|one| !is_outside(one));
            for number in same {
                if !(has_other && is_outside(&all[number])) {
                    all.swap(kept, number);
                    kept += 1;
                }
            }
            start += count;
        }
        all.truncate(kept);
    }

    pub(crate) fn finish(mut self) -> Document {
        self.out.occurrences.sort_unstable_by_key(|occurrence| {
            let is_reference = !occurrence.is_definition;
            (occurrence.place, is_reference, occurrence.symbol)
        });
        self.out.occurrences.dedup();
        self.drop_outside();
        let start = Place {
            start_line: 0,
            start_column: 0,
            end_line: 0,
            end_column: 0,
        };
        let first = self.out.occurrences.first();
        let is_named = first.is_some_and(|first| first.place == start && first.is_definition);
        if !is_named && self.role != Role::Consumer {
            let symbol = self.out.symbols.len() as u32;
            self.out.symbols.push(file_symbol(L::NAME, &self.out.path));
            self.out.occurrences.insert(
                0,
                Occurrence {
                    place: start,
                    symbol,
                    is_definition: true,
                },
            );
            let name = self.out.path.rsplit('/').next().unwrap_or_default();
            self.out.declarations.push(Declaration {
                symbol,
                name: name.to_owned(),
                kind: SymbolKind::File,
                implements: Vec::new(),
                of_type: None,
            });
        }
        self.out
    }
}

/// One line for every occurrence, for tests and for looking at an index. Lines and columns count
/// from one, as editors do.
impl fmt::Display for Document {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let symbol = |number: u32| self.symbols[number as usize].as_str();
        let declarations = self.declarations.iter();
        let declarations = declarations
            .map(|declaration| (declaration.symbol, declaration))
            .collect::<FxHashMap<_, _>>();
        for occurrence in &self.occurrences {
            let place = occurrence.place;
            write!(out, "{}:{}-", place.start_line + 1, place.start_column + 1)?;
            if place.end_line != place.start_line {
                write!(out, "{}:", place.end_line + 1)?;
            }
            let role = if occurrence.is_definition { "=" } else { "->" };
            let name = symbol(occurrence.symbol);
            write!(out, "{} {role} {name}", place.end_column + 1)?;
            let declaration = declarations.get(&occurrence.symbol);
            if let Some(declaration) = declaration.filter(|_| occurrence.is_definition) {
                write!(out, " {:?}", declaration.kind)?;
                for implemented in &declaration.implements {
                    write!(out, " implements {}", symbol(*implemented))?;
                }
                if let Some(ty) = declaration.of_type {
                    write!(out, " of {}", symbol(ty))?;
                }
            }
            writeln!(out)?;
        }
        Ok(())
    }
}
