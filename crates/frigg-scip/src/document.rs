//! Per-file SCIP documents and bounded emission of definitions and references.

use std::fmt;
use std::ops::Range;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::symbols::{Key, Symbols, file_symbol, outside_symbol, symbol_in_package};
use crate::{Budget, Language, Name, Role, open_symbol};

/// SCIP metadata marker for a binding with no written declaration, not a shared target.
pub const IMPLICIT_BLOCK_PARAMETER: &str = "frigg implicit . . block_parameter:";

/// Metadata on the callee span, not a lexical reference to the invoked method.
pub const IMPLICIT_CALL_SUFFIX: &str = "dispatch:";

/// One indexed file. All symbol numbers index this document's `symbols` table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    pub path: String,
    pub symbols: Vec<String>,
    /// Sorted by place, with definitions before references at the same span.
    /// Non-consumers start with a file or module definition at `0..0`.
    pub occurrences: Vec<Occurrence>,
    pub declarations: Vec<Declaration>,
}

/// Half-open span with zero-based lines and UTF-8 byte columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

/// One definition or reference. A single span may have multiple meanings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub place: Place,
    pub symbol: u32,
    pub is_definition: bool,
}

/// Definition metadata with relationships expressed as document-local symbol numbers.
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

/// Declaration kinds used by built-in resolvers before conversion to SCIP.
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
    /// Singleton with members, such as Kotlin's `object`.
    Object,
    /// Members defined separately from their type.
    Impl,
    /// Function-local jump target, not a parameter label.
    Label,
    Field,
    Property,
    Getter,
    Setter,
    Function,
    Constructor,
    /// Requires a receiver.
    Method,
    /// Associated function without a receiver.
    StaticMethod,
    Macro,
    Constant,
    Variable,
    StaticVariable,
    Parameter,
    TypeAlias,
    AssociatedType,
    TypeParameter,
    Type,
}

/// An open reference and the sole same-named project candidate for [`Language::can_guess`].
#[derive(Debug, Clone, Copy)]
pub struct Guess<'g> {
    /// Candidate SCIP symbol, including its [`crate::Suffix`].
    pub symbol: &'g str,
    pub name: &'g str,
    /// `before`, `written` and `after` split the source line at the reference.
    pub before: &'g str,
    pub written: &'g str,
    pub after: &'g str,
}

/// Resolver identity before conversion to a document-local symbol number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// Stable across files.
    Symbol(Key),
    /// Number assigned by the resolver, unique only within this file.
    Local(u32),
}

impl From<Key> for Target {
    fn from(key: Key) -> Self {
        Self::Symbol(key)
    }
}

/// Borrowed metadata for [`Writer::define`], with relationships keyed by the project.
#[derive(Debug, Clone, Copy)]
pub struct Definition<'a> {
    /// Original source spelling.
    pub name: &'a str,
    pub kind: SymbolKind,
    /// Known base types, interfaces or overridden members.
    pub implements: &'a [Key],
    /// Value type or target type of an impl.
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

/// Collects occurrences in any order using half-open byte ranges into the source text.
/// Use UTF-8 character boundaries: [`Self::open`] and [`Self::outside`] take their
/// spelling from that slice. Report each meaning of a shared span; identical
/// occurrences collapse.
///
/// Exhausted project or file budgets force subsequent references open and suppress
/// definition relationships. Emit definitions first: the document size limit drops
/// subsequent output regardless of budget.
pub struct Writer<'a, L> {
    language: &'a L,
    symbols: &'a Symbols,
    budget: &'a Budget,
    /// False on project budget exhaustion.
    can_link: bool,
    role: Role,
    text: &'a str,
    lines: Vec<u32>,
    out: Document,
    numbers: FxHashMap<Target, u32>,
    open: FxHashMap<&'a str, u32>,
    outside: FxHashMap<&'a str, u32>,
    implicit_calls: FxHashMap<Key, u32>,
    implicit_block_parameter: Option<u32>,
    /// External package and optional member, distinct from unqualified outside names.
    packages: FxHashMap<(Name, Option<Name>), u32>,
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
            implicit_calls: FxHashMap::default(),
            implicit_block_parameter: None,
            packages: FxHashMap::default(),
            left: (64 << 10) + text.len() * 64,
        }
    }

    /// Defines a target. A module definition at `0..0` replaces the synthetic
    /// file definition that non-consumers would otherwise receive.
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

    /// Links a certain reference to a project, library or local target.
    pub fn refer(&mut self, at: Range<usize>, target: impl Into<Target>) {
        if !self.is_certain() {
            return self.open(at);
        }
        if let Some(symbol) = self.symbol(target.into()) {
            self.add(at, symbol, false);
        }
    }

    /// Record a proven dispatch alongside the callable value's own reference.
    pub fn implicit_call(&mut self, at: Range<usize>, target: Key) {
        if !self.is_certain() {
            return;
        }
        let symbol = self.implicit_calls.get(&target).copied().or_else(|| {
            let mut name = self.symbols.text(target)?;
            name.push_str(IMPLICIT_CALL_SUFFIX);
            let symbol = self.push(name)?;
            self.implicit_calls.insert(target, symbol);
            Some(symbol)
        });
        if let Some(symbol) = symbol {
            self.add(at, symbol, false);
        }
    }

    /// Records a compiler-supplied block parameter without linking uses across blocks.
    pub fn implicit_block_parameter(&mut self, at: Range<usize>) {
        if !self.is_certain() {
            return self.open(at);
        }
        let symbol = self.implicit_block_parameter.or_else(|| {
            let symbol = self.push(IMPLICIT_BLOCK_PARAMETER.to_owned())?;
            self.implicit_block_parameter = Some(symbol);
            Some(symbol)
        });
        if let Some(symbol) = symbol {
            self.add(at, symbol, false);
        }
    }

    /// Rules out every project declaration, including locals, without identifying a target.
    ///
    /// Other meanings at the same span take precedence, e.g. a local value paired
    /// with an external key in `{ length }`.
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

    /// Groups uses of a known external package (`None`) or member (`Some`). Unlike
    /// [`Self::outside`], this survives other meanings at the same span. For bundled
    /// declarations use [`Symbols::outside_package`].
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

    /// Records a possible project reference without choosing a target.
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

    /// Records an open reference under another spelling, e.g. `UserCard` for `<user-card>`.
    pub fn open_as(&mut self, at: Range<usize>, name: &str) {
        let known = self.open.get(name).copied();
        let symbol = known.or_else(|| self.push(open_symbol(self.language, name)));
        if let Some(symbol) = symbol {
            self.add(at, symbol, false);
        }
    }

    /// Records incomplete implementation coverage without a reference or relationship.
    pub fn open_implementation(&mut self, at: usize, target: Key) {
        if let Some(target) = self.symbols.text(target)
            && let Some(symbol) = self.push(crate::open_implementation_symbol(L::NAME, &target))
        {
            self.add(at..at, symbol, false);
        }
    }

    /// Marks a possible binding at a byte offset. This zero-width annotation
    /// does not replace the occurrence for the written name.
    pub fn open_candidate(&mut self, at: usize, target: impl Into<Target>) {
        self.mark_target(at, target.into(), crate::open_candidate_symbol);
    }

    /// Marks a callback stored for later use. A mutable store can hide calls
    /// through other names, but the store itself is not a call.
    pub fn escape(&mut self, at: usize, target: impl Into<Target>) {
        self.mark_target(at, target.into(), crate::escape_symbol);
    }

    fn mark_target(&mut self, at: usize, target: Target, marker: fn(&str, &str) -> String) {
        if !self.is_certain() {
            return;
        }
        let target = match target {
            Target::Symbol(key) => self.symbols.text(key),
            // Match the file-qualified ID used by the reader. Local numbers repeat across files.
            Target::Local(number) => Some(format!("local {}:local {number}", self.out.path)),
        };
        if let Some(target) = target
            && let Some(symbol) = self.push(marker(L::NAME, &target))
        {
            self.add(at..at, symbol, false);
        }
    }

    fn is_certain(&self) -> bool {
        self.can_link && !self.budget.is_spent()
    }

    fn take(&mut self, bytes: usize) -> bool {
        // Once full, reject even smaller entries.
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

    /// Requires adjacent equal spans. Only unqualified outside markers are redundant.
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

/// Diagnostic listing with one-based lines and byte columns, unlike [`Place`].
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
