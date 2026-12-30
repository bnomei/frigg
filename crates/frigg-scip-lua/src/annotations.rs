//! Parses the [LuaCATS annotations](https://luals.github.io/wiki/annotations/) that
//! affect name resolution, including generics, overloads and inline casts.

use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::facts::{ANY, Alias, Class, Expr, List, NONE, Name, Set, SetKind, Type, TypeId};
use crate::lower::{Lower, MAX_RESULTS};
use crate::syntax::{Kind, NodeExt, Span};

/// Leading or trailing annotations associated with one statement, field or function.
#[derive(Debug, Default)]
pub(crate) struct Notes {
    /// File-local ID of the last annotated class or enum.
    pub class: Option<u32>,
    pub parameters: Vec<(Name, Span, TypeId)>,
    returns: Vec<TypeId>,
    pub overloads: Vec<TypeId>,
    /// Shared result list for functions covered by this annotation block.
    pub results: List,
    /// From `@type`, one for each variable.
    pub types: Vec<TypeId>,
    generics: Vec<Name>,
    pub module: Option<Name>,
}

impl Notes {
    fn is_empty(&self) -> bool {
        self.class.is_none()
            && self.parameters.is_empty()
            && self.returns.is_empty()
            && self.types.is_empty()
            && self.module.is_none()
    }

    /// Unions overload results by position when a base return annotation is present.
    fn finish(mut self, lower: &mut Lower<'_>) -> Option<Self> {
        if self.is_empty() {
            return None;
        }
        if !self.returns.is_empty() && !self.overloads.is_empty() {
            for position in 0..MAX_RESULTS as usize {
                let mut all = Vec::new();
                all.extend(self.returns.get(position));
                for overload in &self.overloads {
                    match lower.facts.types[*overload as usize] {
                        Type::Function(results) => {
                            let results = &lower.facts.type_lists[results.range()];
                            all.extend(results.get(position));
                        }
                        _ => all.push(ANY),
                    }
                }
                if all.is_empty() {
                    break;
                }
                let list = lower.type_list(&all);
                let ty = lower.add_type(Type::OneOf(list), Span::default());
                match self.returns.get_mut(position) {
                    Some(result) => *result = ty,
                    None => self.returns.push(ty),
                }
            }
        }
        self.results = lower.type_list(&self.returns);
        Some(self)
    }
}

/// Pending annotations indexed by the row of the node they describe.
#[derive(Debug, Default)]
pub(crate) struct AllNotes {
    before: FxHashMap<usize, Notes>,
    /// Trailing annotations include the comment's start offset.
    behind: FxHashMap<usize, (usize, Notes)>,
    /// `--[[@as type]]` casts indexed by the preceding expression's end offset.
    casts: FxHashMap<usize, TypeId>,
    /// Positional inputs pending a local implementation or a callable field declaration.
    pub function_parameters: FxHashMap<TypeId, Vec<TypeId>>,
}

impl AllNotes {
    /// Consume annotations once so nested nodes cannot inherit the same notes.
    pub(crate) fn take(&mut self, node: Node<'_>, text: &str) -> Option<Notes> {
        if self.before.is_empty() && self.behind.is_empty() {
            return None;
        }
        let row = node.start_position().row;
        if let Some(notes) = self.before.remove(&row) {
            return Some(notes);
        }
        let (start, _) = self.behind.get(&row)?;
        // A nested or intervening statement may own this trailing annotation instead.
        let between = text.get(node.end_byte()..*start)?;
        let is_next = between.bytes().all(|byte| b" \t,;".contains(&byte));
        is_next.then(|| self.behind.remove(&row).map(|(_, notes)| notes))?
    }

    pub(crate) fn take_function(&mut self, node: Node<'_>, text: &str) -> Option<Notes> {
        if self.before.is_empty() && self.behind.is_empty() {
            return None;
        }
        let row = node.start_position().row;
        // A block above `map(function(...)` must not type its nested callback.
        if let Some(notes) = self.before.remove(&row) {
            return starts_line(text, node.start_byte()).then_some(notes);
        }
        // In `call(arg, ---@param ...` the comma separates the note from `arg`.
        // Only the direct callback starting the next line can claim it.
        let previous = row.checked_sub(1)?;
        let (start, notes) = self.behind.get(&previous)?;
        let list = node.parent()?;
        if notes.parameters.is_empty()
            || list.k() != Kind::Arguments
            || list.has_error()
            || !text[*start..].starts_with("---")
            || !text[..*start].trim_end().ends_with(',')
            || !starts_line(text, node.start_byte())
        {
            return None;
        }
        self.behind.remove(&previous).map(|(_, notes)| notes)
    }

    pub(crate) fn take_cast(&mut self, node: Node<'_>) -> Option<TypeId> {
        match self.casts.is_empty() {
            true => None,
            false => self.casts.remove(&node.end_byte()),
        }
    }
}

fn starts_line(text: &str, start: usize) -> bool {
    let line = text[..start].rfind('\n').map_or(0, |at| at + 1);
    text[line..start].trim().is_empty()
}

pub(crate) fn read_notes(lower: &mut Lower<'_>, root: Node<'_>) {
    let mut run = Notes::default();
    // The row after the last comment of the run.
    let mut next_row = usize::MAX;
    let mut around = None;
    let comments = root.descendants().filter(|node| node.k() == Kind::Comment);
    for comment in comments {
        let text = comment.text(lower.text);
        let start = comment.start_byte();
        let row = comment.start_position().row;
        if let Some(inner) = text.strip_prefix("--[") {
            let inner = inner.trim_start_matches('=');
            let Some(inner) = inner
                .strip_prefix('[')
                .filter(|inner| inner.starts_with('@'))
            else {
                continue;
            };
            let place = start + text.len() - inner.len();
            read_behind(lower, inner, place, start, row);
            continue;
        }
        let Some(inner) = text.strip_prefix("---") else {
            continue;
        };
        if !starts_line(lower.text, start) {
            read_behind(lower, inner, start + 3, start, row);
            continue;
        }
        if row != next_row {
            if let Some(notes) = std::mem::take(&mut run).finish(lower) {
                lower.notes.before.insert(next_row, notes);
            }
            around = None;
        }
        read_line(lower, inner, start + 3, &mut run, &mut around);
        next_row = row + 1;
    }
    if let Some(notes) = run.finish(lower) {
        lower.notes.before.insert(next_row, notes);
    }
}

/// Keep trailing annotations on their own row until their owner claims them.
fn read_behind(lower: &mut Lower<'_>, text: &str, place: usize, start: usize, row: usize) {
    let mut notes = Notes::default();
    read_line(lower, text, place, &mut notes, &mut None);
    if text.trim_start().starts_with("@as") {
        let end = lower.text[..start].trim_end().len();
        let ty = notes.types.first().copied();
        lower.notes.casts.extend(ty.map(|ty| (end, ty)));
    } else if let Some(notes) = notes.finish(lower) {
        lower.notes.behind.insert(row, (start, notes));
    }
}

/// Declaration context shared by consecutive annotation lines.
struct Around {
    class: crate::facts::ExprId,
    generics: Vec<Name>,
}

/// Reads one line. `text` starts after the dashes, at `start` in the file.
fn read_line(
    lower: &mut Lower<'_>,
    text: &str,
    start: usize,
    notes: &mut Notes,
    around: &mut Option<Around>,
) {
    let trimmed = text.trim_start();
    let start = start + text.len() - trimmed.len();
    let Some(tag) = trimmed.strip_prefix('@') else {
        return;
    };
    let length = tag
        .find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_')
        .unwrap_or(tag.len());
    let (tag, rest) = tag.split_at(length);
    let mut reader = Reader {
        text: rest,
        start: start + 1 + length,
        at: 0,
        lower,
        is_cut: false,
        parameter_default: (tag == "type").then_some(NONE),
        generics: &notes.generics,
        class_generics: around.as_ref().map_or(&[], |around| &around.generics),
    };
    match tag {
        "class" | "enum" => {
            reader.skip_group();
            let Some((name, span)) = reader.name() else {
                return;
            };
            let mut generics = Vec::new();
            if reader.eat('<') {
                while let Some((name, _)) = reader.name() {
                    generics.push(name);
                    if !reader.eat(',') {
                        break;
                    }
                }
                reader.eat('>');
            }
            reader.class_generics = &generics;
            let mut parents = Vec::new();
            if reader.eat(':') {
                loop {
                    let parent = reader.postfix(0);
                    parents.push(if reader.is_cut { ANY } else { parent });
                    if !reader.eat(',') {
                        break;
                    }
                }
            }
            let parents = lower.type_list(&parents);
            notes.class = Some(lower.facts.classes.len() as u32);
            lower.facts.classes.push(Class {
                name,
                parents,
                value: NONE,
            });
            lower.places.classes.push(span);
            let ty = lower.add_type(
                Type::Named {
                    name,
                    arguments: List::default(),
                },
                Span::default(),
            );
            let class = lower.add_expr(Expr::Typed(ty));
            *around = Some(Around { class, generics });
        }
        "field" => {
            for scope in ["private", "protected", "public", "package"] {
                reader.word(scope);
            }
            let (Some(around), Some(class)) = (around.as_ref(), notes.class) else {
                return;
            };
            let mut string_index = false;
            let (name, span) = if reader.eat('[') {
                reader.space();
                match reader.quoted() {
                    Some(found) => {
                        reader.eat(']');
                        found
                    }
                    None => {
                        let start = reader.at;
                        reader.ty();
                        let key = reader.text[start..reader.at].trim();
                        string_index = reader.eat(']') && key == "string";
                        (NONE, Span::default())
                    }
                }
            } else {
                match reader.name() {
                    Some(found) => found,
                    None => return,
                }
            };
            reader.eat('?');
            reader.parameter_default = (name != NONE || string_index).then_some(ANY);
            let ty = reader.ty();
            lower.add_typed_set(around.class, name, span, ty);
            // Even a non-callable or incompatible index must block a competing signature.
            let inputs = match lower.notes.function_parameters.remove(&ty) {
                Some(inputs) => lower.type_list(&inputs),
                None if name == NONE => List::default(),
                None => return,
            };
            lower.facts.field_parameters.push((class, name, inputs));
        }
        "param" => {
            let Some((name, span)) = reader.name() else {
                return;
            };
            reader.eat('?');
            let ty = reader.ty();
            notes.parameters.push((name, span, ty));
        }
        "return" => loop {
            let ty = reader.ty();
            notes.returns.push(ty);
            if !reader.has_comma_after_name() {
                break;
            }
        },
        "type" | "as" => loop {
            let ty = reader.ty();
            notes.types.push(ty);
            if !reader.eat(',') {
                break;
            }
        },
        "generic" => {
            let mut generics = Vec::new();
            while let Some((name, _)) = reader.name() {
                generics.push(name);
                if reader.eat(':') {
                    reader.ty();
                }
                if !reader.eat(',') {
                    break;
                }
            }
            notes.generics.extend(generics);
        }
        "alias" => {
            let Some((name, span)) = reader.name() else {
                return;
            };
            let ty = reader.ty();
            lower.facts.aliases.push(Alias { name, ty });
            lower.places.aliases.push(span);
        }
        "module" => {
            reader.space();
            if let Some((name, _)) = reader.quoted() {
                notes.module = Some(name);
            }
        }
        "meta" => {
            if let Some((name, _)) = reader.name() {
                lower.facts.meta = name;
            }
        }
        "overload" => {
            let ty = reader.ty();
            notes.overloads.push(ty);
        }
        "cast" => {
            reader.name();
            reader.ty();
        }
        _ => {}
    }
}

struct Reader<'r, 'a> {
    text: &'r str,
    /// File offset corresponding to the start of `text`.
    start: usize,
    at: usize,
    lower: &'r mut Lower<'a>,
    /// Exceeding the nesting limit invalidates the entire enclosing type.
    is_cut: bool,
    /// Retain positional inputs when set. An untyped parameter is absent on a
    /// forward declaration (`NONE`) and unknown in a stored field signature (`ANY`).
    parameter_default: Option<TypeId>,
    generics: &'r [Name],
    class_generics: &'r [Name],
}

impl Reader<'_, '_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    fn eat(&mut self, letter: char) -> bool {
        self.space();
        let found = self.rest().starts_with(letter);
        if found {
            self.at += letter.len_utf8();
        }
        found
    }

    fn word(&mut self, word: &str) {
        self.space();
        let after = self.rest().strip_prefix(word);
        if after.is_some_and(|after| after.starts_with(' ')) {
            self.at += word.len();
        }
    }

    /// Class modifiers such as `(exact)` do not affect lookup.
    fn skip_group(&mut self) {
        if self.eat('(') {
            self.at += self.rest().find(')').map_or(self.rest().len(), |at| at + 1);
        }
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span {
            start: (self.start + start) as u32,
            end: (self.start + end) as u32,
        }
    }

    /// A name can have parts, as in `vim.api.keyset`.
    fn name(&mut self) -> Option<(Name, Span)> {
        self.space();
        let is_part =
            |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '.' | '-' | '*');
        let rest = self.rest();
        let length = rest.find(|letter| !is_part(letter)).unwrap_or(rest.len());
        let name = rest[..length].trim_end_matches(['.', '-']);
        if name.is_empty() {
            return None;
        }
        let (start, end) = (self.at, self.at + name.len());
        let name = self.lower.name(&self.text[start..end]);
        self.at = end;
        Some((name, self.span(start, end)))
    }

    /// Returns the contents and source span excluding the quotes.
    fn quoted(&mut self) -> Option<(Name, Span)> {
        let rest = self.rest();
        let quote = rest
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''))?;
        let length = rest[1..].find(quote)?;
        let (start, end) = (self.at + 1, self.at + 1 + length);
        self.at = end + 1;
        let name = self.lower.name(&self.text[start..end]);
        Some((name, self.span(start, end)))
    }

    fn has_comma_after_name(&mut self) -> bool {
        if self.eat(',') {
            return true;
        }
        let before = self.at;
        if self.name().is_some() && self.eat(',') {
            return true;
        }
        self.at = before;
        false
    }

    fn ty(&mut self) -> TypeId {
        let ty = self.union(0);
        match self.is_cut {
            true => ANY,
            false => ty,
        }
    }

    /// Abandons the type and marks remaining identifiers open within the work budget.
    fn skip(&mut self) {
        self.is_cut = true;
        while self.at < self.text.len() && self.lower.budget.spend(1) {
            if let Some((name, span)) = self.name() {
                self.lower.facts.open.push(name);
                self.lower.places.open.push(span);
            } else {
                let next = self.rest().chars().next();
                self.at += next.map_or(0, char::len_utf8);
            }
        }
        self.at = self.text.len();
    }

    fn union(&mut self, depth: u32) -> TypeId {
        // LuaCATS permits a leading `|` before the first union member.
        self.eat('|');
        let first = self.postfix(depth);
        let mut all = Vec::new();
        while self.eat('|') {
            all.push(self.postfix(depth));
        }
        if all.is_empty() {
            return first;
        }
        all.push(first);
        let list = self.lower.type_list(&all);
        self.lower.add_type(Type::OneOf(list), Span::default())
    }

    fn postfix(&mut self, depth: u32) -> TypeId {
        let mut ty = self.primary(depth);
        loop {
            let rest = self.rest();
            if rest.starts_with("[]") {
                self.at += 2;
                ty = self.lower.add_type(Type::Array(ty), Span::default());
            } else if rest.starts_with('?') {
                self.at += 1;
            } else {
                return ty;
            }
        }
    }

    fn primary(&mut self, depth: u32) -> TypeId {
        let budget = self.lower.budget;
        let ty = budget.deeper(|| self.known_primary(depth));
        ty.unwrap_or_else(|| {
            self.skip();
            ANY
        })
    }

    fn known_primary(&mut self, depth: u32) -> TypeId {
        self.space();
        let depth = depth + 1;
        let add = |reader: &mut Self, ty| reader.lower.add_type(ty, Span::default());
        match self.rest().chars().next() {
            Some('(') => {
                self.at += 1;
                let ty = self.union(depth);
                while self.eat(',') {
                    self.union(depth);
                }
                self.eat(')');
                ty
            }
            Some('[') => {
                self.at += 1;
                let mut all = vec![self.union(depth)];
                while self.eat(',') {
                    all.push(self.union(depth));
                }
                self.eat(']');
                let list = self.lower.type_list(&all);
                let one = add(self, Type::OneOf(list));
                add(
                    self,
                    Type::Values {
                        value: one,
                        string_inputs: List::default(),
                    },
                )
            }
            Some('{') => {
                self.at += 1;
                self.shape(depth)
            }
            Some('"' | '\'') => {
                if self.quoted().is_none() {
                    self.at = self.text.len();
                }
                add(self, Type::Text)
            }
            Some('`') => {
                self.at += 1;
                let name = self.name();
                self.eat('`');
                match name {
                    Some((name, _)) => add(self, Type::Quoted(name)),
                    None => ANY,
                }
            }
            Some('-') => {
                self.at += 1;
                self.name();
                add(self, Type::Plain)
            }
            _ => self.named(depth),
        }
    }

    fn shape(&mut self, depth: u32) -> TypeId {
        let ty = self.lower.add_type(Type::Shape, Span::default());
        let table = self.lower.add_expr(Expr::Typed(ty));
        loop {
            let (name, span) = if self.eat('[') {
                let quoted = self.quoted();
                if quoted.is_none() {
                    self.union(depth);
                }
                self.eat(']');
                quoted.unwrap_or((NONE, Span::default()))
            } else {
                match self.name() {
                    Some(found) => found,
                    None => break,
                }
            };
            self.eat('?');
            if self.eat(':') {
                let ty = self.union(depth);
                self.lower.add_typed_set(table, name, span, ty);
            }
            if !self.eat(',') && !self.eat(';') {
                break;
            }
        }
        self.eat('}');
        ty
    }

    fn named(&mut self, depth: u32) -> TypeId {
        let add = |reader: &mut Self, ty| reader.lower.add_type(ty, Span::default());
        let Some((name, span)) = self.name() else {
            return ANY;
        };
        let text = &self.text[span.start as usize - self.start..span.end as usize - self.start];
        match text {
            "fun" => return self.function(depth),
            "async" if self.rest().trim_start().starts_with("fun(") => {
                self.space();
                self.at += "fun".len();
                return self.function(depth);
            }
            "string" => return add(self, Type::Text),
            "nil" | "boolean" | "number" | "integer" | "true" | "false" | "void" | "thread" => {
                return add(self, Type::Plain);
            }
            "any" | "unknown" | "userdata" | "lightuserdata" | "function" | "..." | "*" => {
                return ANY;
            }
            _ if text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.') =>
            {
                return add(self, Type::Plain);
            }
            _ => {}
        }
        let mut arguments = Vec::new();
        let mut string_inputs = List::default();
        if self.rest().starts_with('<') {
            self.at += 1;
            let start = self.at;
            arguments.push(self.union(depth));
            // A quoted literal also lowers to Text but does not accept every string.
            let string_key = text == "table" && self.text[start..self.at].trim() == "string";
            let previous = self.parameter_default;
            if string_key {
                self.parameter_default = Some(ANY);
            }
            while self.eat(',') {
                arguments.push(self.union(depth));
            }
            self.parameter_default = previous;
            if self.eat('>')
                && string_key
                && let [_, value] = arguments.as_slice()
                && let Some(inputs) = self.lower.notes.function_parameters.remove(value)
            {
                string_inputs = self.lower.type_list(&inputs);
            }
        }
        if text == "table" {
            return match arguments.last() {
                Some(&value) => add(
                    self,
                    Type::Values {
                        value,
                        string_inputs,
                    },
                ),
                None => ANY,
            };
        }
        let count = self.class_generics.len() + self.generics.len();
        if !self.lower.budget.spend(count) || self.class_generics.contains(&name) {
            return ANY;
        }
        if self.generics.contains(&name) {
            return add(self, Type::Parameter(name));
        }
        let arguments = self.lower.type_list(&arguments);
        self.lower.add_type(Type::Named { name, arguments }, span)
    }

    fn function(&mut self, depth: u32) -> TypeId {
        let is_generic = self.rest().starts_with('<');
        if is_generic {
            self.at += self.rest().find('>').map_or(self.rest().len(), |at| at + 1);
        }
        let mut parameters = Vec::new();
        let mut results = Vec::new();
        if self.eat('(') {
            loop {
                if self.name().is_none() {
                    break;
                }
                self.eat('?');
                let ty = self.eat(':').then(|| self.union(depth));
                if !is_generic && let Some(default) = self.parameter_default {
                    parameters.push(ty.unwrap_or(default));
                }
                if !self.eat(',') {
                    break;
                }
            }
            if !self.eat(')') {
                parameters.clear();
            }
            if self.eat(':') {
                results.push(self.union(depth));
                while depth == 1 && self.eat(',') {
                    results.push(self.union(depth));
                }
            }
        }
        let results = self.lower.type_list(&results);
        let ty = self
            .lower
            .add_type(Type::Function(results), Span::default());
        if !parameters.is_empty() {
            self.lower.notes.function_parameters.insert(ty, parameters);
        }
        ty
    }
}

impl Lower<'_> {
    fn add_typed_set(&mut self, table: u32, name: Name, span: Span, ty: TypeId) {
        let value = self.add_expr(Expr::Typed(ty));
        self.facts.sets.push(Set {
            table,
            name,
            value,
            kind: SetKind::Annotated,
            ty,
        });
        self.places.sets.push(span);
    }
}
