//! What comments say about types, in the notation of PHPDoc, PHPStan and Psalm.

use std::collections::hash_map::Entry;

use frigg_scip::Name;
use rustc_hash::FxHashMap;

use crate::facts::Template;
use crate::names::{Context, builtin_type, is_relative_class};
use crate::syntax::Span;
use crate::types::{Conditional, MAX_TEMPLATES, Related, Scope, Subject, Ty, class_name};

/// How many types with a name of their own a comment can declare.
const MAX_ALIASES: usize = 200;

/// A class that a comment mentions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mention {
    pub place: Span,
    /// `None` if nobody knows what the name means.
    pub class: Option<Name>,
}

impl Mention {
    /// Where the last part of the name is.
    pub(crate) fn last_part(&self, source: &str) -> Span {
        let Span { start, end } = self.place;
        let text = source.get(start as usize..end as usize);
        let last = text
            .and_then(|text| text.rfind('\\'))
            .map_or(0, |at| at + 1);
        Span {
            start: start + last as u32,
            end,
        }
    }
}

/// `@method` or `@property`.
#[derive(Debug, Clone)]
pub(crate) struct DocMember<'t> {
    pub name: &'t str,
    pub place: Span,
    pub is_method: bool,
    pub ty: Option<Ty>,
}

/// Everything that a comment says.
#[derive(Debug, Default)]
pub(crate) struct Doc<'t> {
    pub templates: Vec<Template>,
    pub parameters: Vec<(&'t str, Ty)>,
    /// What `$this` is in a closure that is passed for a parameter.
    pub closure_this: Vec<(&'t str, Ty)>,
    pub result: Option<Ty>,
    /// The name is empty if the comment leaves it out.
    pub variables: Vec<(&'t str, Ty)>,
    pub globals: Vec<(&'t str, Ty)>,
    pub parents: Vec<Ty>,
    pub traits: Vec<Ty>,
    pub mixins: Vec<Ty>,
    pub members: Vec<DocMember<'t>>,
    pub mentions: Vec<Mention>,
}

/// Whether PHP keeps a comment for the declaration behind it.
pub(crate) fn is_doc_comment(comment: &str) -> bool {
    let rest = comment.strip_prefix("/**");
    rest.is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_whitespace()))
}

struct Tag<'t> {
    name: &'t str,
    /// Where the text behind the name is in the comment.
    start: usize,
    end: usize,
}

/// Splits a comment into its tags.
fn tags(comment: &str) -> Vec<Tag<'_>> {
    let mut found = Vec::<Tag<'_>>::new();
    let mut start = 0;
    let end = comment.strip_suffix("*/").map_or(comment.len(), str::len);
    for (number, line) in comment[..end].split_inclusive('\n').enumerate() {
        let mut text = line.trim_start();
        if number == 0 {
            text = text.trim_start_matches("/**");
        } else {
            text = text.strip_prefix('*').unwrap_or(text);
        }
        text = text.trim_start();
        if let Some(tag) = text.strip_prefix('@') {
            let length = tag
                .find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '-')
                .unwrap_or(tag.len());
            let at = start + line.len() - tag.len();
            if let Some(last) = found.last_mut() {
                last.end = start;
            }
            found.push(Tag {
                name: &tag[..length],
                start: at + length,
                end,
            });
        }
        start += line.len();
    }
    found
}

/// Which of the tools a tag is for. What is written for a tool is more exact.
fn split_prefix(name: &str) -> (u8, &str) {
    for (rank, prefix) in [(3, "phpstan-"), (2, "psalm-"), (1, "phan-")] {
        if let Some(name) = name.strip_prefix(prefix) {
            return (rank, name);
        }
    }
    (0, name)
}

fn is_template_tag(name: &str) -> bool {
    matches!(
        name,
        "template" | "template-covariant" | "template-contravariant"
    )
}

impl<'t> Doc<'t> {
    /// Whether the text is a comment that can have tags.
    pub(crate) fn is_doc(comment: &str) -> bool {
        is_doc_comment(comment) && comment.contains('@')
    }

    /// Adds the type parameters that a comment declares to the context.
    pub(crate) fn declare_templates(comment: &str, scope: Scope, context: &mut Context<'_>) {
        let before = context.templates.len();
        for tag in tags(comment) {
            let (_, name) = split_prefix(tag.name);
            let mut words = comment[tag.start..tag.end].split_whitespace();
            let Some(first) = words.next() else { continue };
            if is_template_tag(name) {
                match context.templates.len() < before + MAX_TEMPLATES {
                    true => context.templates.push((scope, Name::of(first))),
                    false => context.has_more = true,
                }
            } else if name == "type" || name == "import-type" {
                if context.aliases.len() >= MAX_ALIASES {
                    context.has_more = true;
                    continue;
                }
                // `@phpstan-type Name = int` and `@phpstan-import-type Name from Other as Alias`
                let alias = match (name, words.nth(1), words.next(), words.next()) {
                    ("import-type", _, Some("as"), Some(alias)) => alias,
                    _ => first.trim_end_matches('='),
                };
                context.aliases.push(Name::of(alias));
            }
        }
    }

    /// Reads a comment that starts at `offset`.
    pub(crate) fn parse(comment: &'t str, offset: usize, context: &Context<'_>) -> Self {
        let mut doc = Self::default();
        if !Self::is_doc(comment) {
            return doc;
        }
        let mut result_rank = 0;
        let mut variable_rank = 0;
        // Positions in the lists of `doc`, and for parameters the rank.
        let mut parameters = FxHashMap::<&str, (usize, u8)>::default();
        let mut variables = FxHashMap::<&str, usize>::default();
        let mut members = FxHashMap::<(bool, Name), usize>::default();
        for tag in tags(comment) {
            let (rank, name) = split_prefix(tag.name);
            // Without a budget, the parser only finds the names.
            let _ = context.budget.spend(1 + (tag.end - tag.start) / 8);
            let mut parser = TypeParser {
                text: &comment[..tag.end],
                at: tag.start,
                offset,
                context,
                mentions: Vec::new(),
            };
            match name {
                "return" => {
                    // It says something, even if nobody can read it.
                    let ty = parser.whole_type().unwrap_or(Ty::Unknown);
                    doc.result = Some(match doc.result.take() {
                        Some(known) if rank < result_rank => known,
                        Some(known) if rank == result_rank => known.or(ty),
                        _ => ty,
                    });
                    result_rank = result_rank.max(rank);
                }
                "param" => {
                    if let Some((ty, name, _)) = parser.typed_variable() {
                        match parameters.get_mut(name) {
                            Some((_, known)) if *known > rank => {}
                            Some((at, known)) if *known == rank => {
                                add_type(&mut doc.parameters[*at].1, ty);
                            }
                            Some((at, known)) => {
                                *known = rank;
                                doc.parameters[*at].1 = ty;
                            }
                            None => {
                                parameters.insert(name, (doc.parameters.len(), rank));
                                doc.parameters.push((name, ty));
                            }
                        }
                    }
                }
                "param-closure-this" => {
                    let variable = parser.typed_variable();
                    doc.closure_this
                        .extend(variable.map(|(ty, name, _)| (name, ty)));
                }
                "var" => {
                    if let Some(ty) = parser.whole_type() {
                        let name = parser.variable().map_or("", |(name, _)| name);
                        if rank > variable_rank {
                            doc.variables.clear();
                            variables.clear();
                            variable_rank = rank;
                        }
                        if rank == variable_rank {
                            match variables.get(name) {
                                Some(at) => add_type(&mut doc.variables[*at].1, ty),
                                None => {
                                    variables.insert(name, doc.variables.len());
                                    doc.variables.push((name, ty));
                                }
                            }
                        }
                    }
                }
                "global" => {
                    let variable = parser.typed_variable();
                    doc.globals.extend(variable.map(|(ty, name, _)| (name, ty)));
                }
                "throws" => {
                    parser.whole_type();
                }
                "extends" | "implements" | "template-extends" | "template-implements" => {
                    doc.parents.extend(parser.whole_type());
                }
                "use" | "template-use" => doc.traits.extend(parser.whole_type()),
                "mixin" => doc.mixins.extend(parser.whole_type()),
                "property" | "property-read" | "property-write" => {
                    if let Some((ty, name, place)) = parser.typed_variable() {
                        let member = DocMember {
                            name,
                            place,
                            is_method: false,
                            ty: Some(ty),
                        };
                        doc.add_member(&mut members, member);
                    }
                }
                "method" => {
                    if let Some(member) = parser.method() {
                        doc.add_member(&mut members, member);
                    }
                }
                name if is_template_tag(name) => {
                    let text = &parser.text[parser.at..];
                    let Some(name) = text.split_whitespace().next() else {
                        continue;
                    };
                    parser.skip_space();
                    parser.at += name.len();
                    let name = Name::of(name);
                    let bound = match parser.word("of") {
                        true => parser.whole_type(),
                        false => None,
                    };
                    if doc.templates.len() < MAX_TEMPLATES
                        && !doc.templates.iter().any(|known| known.name == name)
                    {
                        doc.templates.push(Template { name, bound });
                    }
                }
                _ => {}
            }
            doc.mentions.append(&mut parser.mentions);
        }
        doc
    }

    /// Adds a member. A comment can have one several times, for example with other parameters.
    fn add_member(&mut self, known: &mut FxHashMap<(bool, Name), usize>, member: DocMember<'t>) {
        let name = match member.is_method {
            true => class_name(member.name),
            false => Name::of(member.name),
        };
        match known.entry((member.is_method, name)) {
            Entry::Occupied(at) => {
                let ty = &mut self.members[*at.get()].ty;
                *ty = Some(match (ty.take(), member.ty) {
                    (Some(one), Some(other)) => one.or(other),
                    _ => Ty::Unknown,
                });
            }
            Entry::Vacant(entry) => {
                entry.insert(self.members.len());
                self.members.push(member);
            }
        }
    }
}

/// Adds what another tag says about the same thing.
fn add_type(known: &mut Ty, other: Ty) {
    *known = std::mem::replace(known, Ty::Never).or(other);
}

/// Whether a name in a type is no class.
fn is_known_type(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains('-')
        || is_relative_class(&lower)
        || builtin_type(&lower).is_some()
        || (lower == name && OTHER_SCALARS.contains(&name) || name == "list")
}

/// Names of types without members that only the tools know.
const OTHER_SCALARS: [&str; 7] = [
    "integer", "boolean", "double", "scalar", "numeric", "number", "resource",
];

/// The names behind `laravel-` in `std/laravel.php`.
fn related(name: &str) -> Option<Related> {
    Some(match name {
        "factory" => Related::Factory,
        "builder" => Related::Builder,
        "collection" => Related::Collection,
        "model" => Related::Model,
        "one" => Related::One,
        "many" => Related::Many,
        "made" => Related::Made,
        "user" => Related::User,
        "number" => Related::Number,
        _ => return None,
    })
}

struct TypeParser<'t, 'c> {
    /// The comment up to the end of the tag.
    text: &'t str,
    at: usize,
    /// Where the comment starts in the file.
    offset: usize,
    context: &'c Context<'c>,
    mentions: Vec<Mention>,
}

fn is_name_part(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, '_' | '\\' | '-') || !letter.is_ascii()
}

impl<'t> TypeParser<'t, '_> {
    fn rest(&self) -> &'t str {
        &self.text[self.at..]
    }

    /// Skips spaces, line breaks and the `*` at the start of lines.
    fn skip_space(&mut self) {
        loop {
            let rest = self.rest();
            let trimmed = rest.trim_start_matches([' ', '\t', '\r']);
            self.at += rest.len() - trimmed.len();
            let Some(line) = trimmed.strip_prefix('\n') else {
                return;
            };
            let text = line.trim_start_matches([' ', '\t']);
            let text = text.strip_prefix('*').unwrap_or(text);
            self.at = self.text.len() - text.len();
        }
    }

    /// Takes this text if it comes next.
    fn take(&mut self, wanted: &str) -> bool {
        self.skip_space();
        let is_next = self.rest().starts_with(wanted);
        if is_next {
            self.at += wanted.len();
        }
        is_next
    }

    /// Takes a word if it comes next as a whole.
    fn word(&mut self, wanted: &str) -> bool {
        self.skip_space();
        let rest = self.rest().strip_prefix(wanted);
        let is_next = rest.is_some_and(|rest| !rest.starts_with(is_name_part));
        if is_next {
            self.at += wanted.len();
        }
        is_next
    }

    fn name(&mut self) -> Option<(&'t str, Span)> {
        self.skip_space();
        let rest = self.rest();
        let length = rest
            .find(|letter| !is_name_part(letter))
            .unwrap_or(rest.len());
        let name = &rest[..length];
        if name.is_empty() || name.starts_with('-') {
            return None;
        }
        let start = (self.offset + self.at) as u32;
        self.at += length;
        let end = start + length as u32;
        Some((name, Span { start, end }))
    }

    /// A name with `$`, `&$` or `...$` in front. The place includes `$`.
    fn variable(&mut self) -> Option<(&'t str, Span)> {
        self.skip_space();
        let before = self.at;
        self.take("&");
        self.take("...");
        let start = self.at;
        if self.rest().starts_with('$') {
            self.at += 1;
            if !self.rest().starts_with(char::is_whitespace)
                && let Some((name, place)) = self.name()
            {
                let place = Span {
                    start: (self.offset + start) as u32,
                    end: place.end,
                };
                return Some((name, place));
            }
        }
        self.at = before;
        None
    }

    /// `Type $name`, or `$name Type` as some people write it.
    fn typed_variable(&mut self) -> Option<(Ty, &'t str, Span)> {
        if let Some((name, place)) = self.variable() {
            let ty = self.whole_type().unwrap_or(Ty::Unknown);
            return Some((ty, name, place));
        }
        let ty = self.whole_type()?;
        let (name, place) = self.variable()?;
        Some((ty, name, place))
    }

    fn method(&mut self) -> Option<DocMember<'t>> {
        let is_static = self.word("static");
        let before = self.at;
        let mentions = self.mentions.len();
        let first = self.whole_type();
        self.skip_space();
        let (ty, name, place) = if self.rest().starts_with('(') {
            // What looked like a type is the name.
            self.at = before;
            self.mentions.truncate(mentions);
            let (name, place) = self.name()?;
            (is_static.then(|| Ty::Static(Vec::new())), name, place)
        } else {
            let (name, place) = self.name()?;
            (first, name, place)
        };
        self.skip_space();
        if !self.rest().starts_with(['(', '<']) || name.contains(['\\', '-']) {
            return None;
        }
        if self.rest().starts_with('(') {
            self.parameters();
        }
        Some(DocMember {
            name,
            place,
            is_method: true,
            ty,
        })
    }

    /// Reads what is between parentheses as types, each perhaps with a name.
    fn parameters(&mut self) -> Vec<Ty> {
        let mut all = Vec::new();
        if !self.take("(") {
            return all;
        }
        while !self.take(")") {
            let before = self.at;
            // `$this` is a type here.
            let name = self.variable().filter(|(name, _)| *name != "this");
            let ty = match name {
                Some(_) => Ty::Unknown,
                None => {
                    self.at = before;
                    self.nested(Self::union).unwrap_or(Ty::Unknown)
                }
            };
            self.take("=");
            all.push(ty);
            self.variable();
            // Default values are of no interest.
            while !self.rest().is_empty() && !self.rest().starts_with([',', ')']) {
                let letter = self.rest().chars().next().map_or(1, char::len_utf8);
                self.at += letter;
                if self.rest().starts_with("()") {
                    self.at += 2;
                }
            }
            if !self.take(",") && !self.rest().starts_with(')') || self.at == before {
                break;
            }
        }
        all
    }

    fn whole_type(&mut self) -> Option<Ty> {
        self.nested(Self::union).map(Ty::limited)
    }

    fn nested(&mut self, parse: impl FnOnce(&mut Self) -> Option<Ty>) -> Option<Ty> {
        match self.context.budget.deeper(|| parse(self)) {
            Some(ty) => ty,
            None => {
                self.open_part();
                Some(Ty::unclear())
            }
        }
    }

    /// Goes over a type that is too deep, without any recursion. Nothing is known about its names.
    fn open_part(&mut self) {
        let mut brackets = Vec::new();
        // Whether a type can follow at the outermost level.
        let mut is_expected = true;
        loop {
            let before = self.at;
            self.skip_space();
            let rest = self.rest();
            let Some(first) = rest.chars().next() else {
                return;
            };
            let is_inside = !brackets.is_empty();
            match first {
                '(' | '<' | '[' | '{' => brackets.push(first),
                ')' | '>' | ']' | '}' if is_inside => {
                    brackets.pop();
                    is_expected = false;
                }
                '|' | '&' if !rest[1..].starts_with(['$', '.']) => is_expected = true,
                '?' if is_expected || is_inside => {}
                _ if !is_inside && !is_expected => {
                    self.at = before;
                    return;
                }
                '\'' | '"' => {
                    self.at += rest[1..].find(first).map_or(0, |length| length + 1);
                    is_expected = false;
                }
                _ if is_name_part(first) => {
                    let Some((name, place)) = self.name() else {
                        self.at += first.len_utf8();
                        continue;
                    };
                    let next = self.rest().trim_start_matches('?').trim_start_matches(' ');
                    let is_key = brackets.last() == Some(&'{')
                        && next.starts_with(':')
                        && !next.starts_with("::");
                    let is_word = matches!(name, "is" | "not" | "covariant" | "contravariant");
                    let is_number = first.is_ascii_digit();
                    if !is_key && !is_word && !is_number && !is_known_type(name) {
                        self.mentions.push(Mention { place, class: None });
                    }
                    if self.take("::") {
                        self.name();
                    }
                    is_expected = false;
                    continue;
                }
                '$' => {
                    if self.variable().is_some() {
                        is_expected = false;
                        continue;
                    }
                }
                _ if is_inside => {}
                _ => {
                    self.at = before;
                    return;
                }
            }
            self.at += self.rest().chars().next().map_or(0, char::len_utf8);
        }
    }

    fn union(&mut self) -> Option<Ty> {
        let first = self.intersection()?;
        let mut all = vec![first];
        while self.next_operator('|') {
            all.push(self.intersection()?);
        }
        Some(match all.len() {
            1 => all.remove(0),
            _ => Ty::union(all),
        })
    }

    /// Takes `|` or `&` if a type follows. `&$name` is a parameter instead.
    fn next_operator(&mut self, operator: char) -> bool {
        let before = self.at;
        self.skip_space();
        if let Some(rest) = self.rest().strip_prefix(operator)
            && !rest.starts_with(['$', '.'])
            && !rest.starts_with(operator)
        {
            self.at += 1;
            return true;
        }
        if operator == '|' && self.rest().starts_with("|$this") {
            self.at += 1;
            return true;
        }
        self.at = before;
        false
    }

    fn intersection(&mut self) -> Option<Ty> {
        let first = self.postfix()?;
        let mut all = vec![first];
        while self.next_operator('&') {
            all.push(self.postfix()?);
        }
        Some(match all.len() {
            1 => all.remove(0),
            _ => Ty::intersection(all),
        })
    }

    fn postfix(&mut self) -> Option<Ty> {
        let mut ty = self.nested(Self::atom)?;
        while let Some(rest) = self.rest().strip_prefix('[') {
            if rest.starts_with(']') {
                self.at += 2;
                ty = Ty::array(Ty::AnyText, ty);
            } else {
                // `T[K]` is what is stored under a key.
                self.at += 1;
                self.nested(Self::union)?;
                if !self.take("]") {
                    return None;
                }
                ty = Ty::Unknown;
            }
        }
        Some(ty)
    }

    fn atom(&mut self) -> Option<Ty> {
        self.skip_space();
        let rest = self.rest();
        let first = rest.chars().next()?;
        match first {
            '(' => {
                self.at += 1;
                let ty = self.inside_parentheses()?;
                self.take(")").then_some(ty)
            }
            '?' => {
                self.at += 1;
                let ty = self.postfix()?;
                Some(ty.or(Ty::Scalar))
            }
            '\'' | '"' => {
                let length = rest[1..].find(first)?;
                let text = &rest[1..1 + length];
                self.at += length + 2;
                Some(Ty::text(text))
            }
            '0'..='9' | '-' | '+' | '.' => {
                let is_number = |letter: char| {
                    letter.is_ascii_alphanumeric() || matches!(letter, '-' | '+' | '.' | '_')
                };
                let length = rest.find(|letter| !is_number(letter));
                self.at += length.unwrap_or(rest.len());
                Some(Ty::Scalar)
            }
            '$' => {
                let is_this = rest
                    .strip_prefix("$this")
                    .is_some_and(|rest| !rest.starts_with(is_name_part));
                if !is_this {
                    return None;
                }
                self.at += "$this".len();
                Some(Ty::Static(Vec::new()))
            }
            _ => self.named(),
        }
    }

    /// A type in parentheses, or one that depends on something.
    fn inside_parentheses(&mut self) -> Option<Ty> {
        self.skip_space();
        let subject = match self.rest().starts_with('$') && !self.rest().starts_with("$this") {
            true => Subject::Argument(Name::of(self.variable()?.0)),
            false => Subject::Type(self.nested(Self::union)?),
        };
        if !self.word("is") {
            return match subject {
                Subject::Type(ty) => Some(ty),
                Subject::Argument(_) => None,
            };
        }
        self.condition(subject)
    }

    /// What comes after `is`.
    fn condition(&mut self, subject: Subject) -> Option<Ty> {
        let is_negated = self.word("not");
        let before = self.at;
        let is_null = self.word("null");
        self.at = before;
        let test = self.nested(Self::union)?;
        if !self.take("?") {
            return None;
        }
        let yes = self.nested(Self::branch)?;
        if !self.take(":") {
            return None;
        }
        let no = self.nested(Self::branch)?;
        Some(Ty::Conditional(Box::new(Conditional {
            subject,
            test,
            is_null,
            is_negated,
            yes,
            no,
        })))
    }

    /// The branches of a condition can be conditions without parentheses.
    fn branch(&mut self) -> Option<Ty> {
        self.skip_space();
        match self.rest().starts_with('$') && !self.rest().starts_with("$this") {
            true => self.inside_parentheses(),
            false => {
                let ty = self.union()?;
                match self.word("is") {
                    true => self.condition(Subject::Type(ty)),
                    false => Some(ty),
                }
            }
        }
    }

    /// What is between `<` and `>`.
    fn arguments(&mut self) -> Option<Vec<Ty>> {
        let mut all = Vec::new();
        if !self.rest().starts_with('<') {
            return Some(all);
        }
        self.at += 1;
        loop {
            // `covariant T` and `*` tell how strict a parameter is.
            let _ = self.word("covariant") || self.word("contravariant");
            if self.take("*") {
                all.push(Ty::Unknown);
            } else if !(all.is_empty() && self.take(">")) {
                all.push(self.nested(Self::union)?);
            } else {
                return Some(all);
            }
            if self.take(">") {
                return Some(all);
            }
            if !self.take(",") {
                return None;
            }
            if self.take(">") {
                return Some(all);
            }
        }
    }

    /// The parts of `array{key: Type, ...}`.
    fn shape(&mut self) -> Option<Vec<(Name, Ty)>> {
        let mut parts = Vec::new();
        self.at += 1;
        while !self.take("}") {
            if self.take("...") {
                self.arguments()?;
                self.take(",");
                continue;
            }
            let before = self.at;
            let key = self.key();
            let key = match key {
                Some(key) => key,
                None => {
                    self.at = before;
                    Name::of(&parts.len().to_string())
                }
            };
            parts.push((key, self.nested(Self::union)?));
            if !self.take(",") {
                return self.take("}").then_some(parts);
            }
        }
        Some(parts)
    }

    fn key(&mut self) -> Option<Name> {
        self.skip_space();
        let rest = self.rest();
        let text = match rest.chars().next()? {
            quote @ ('\'' | '"') => {
                let length = rest[1..].find(quote)?;
                self.at += length + 2;
                &rest[1..1 + length]
            }
            _ => self.name()?.0,
        };
        self.take("?");
        if !self.take(":") || self.rest().starts_with(':') {
            return None;
        }
        Some(Name::of(text))
    }

    fn named(&mut self) -> Option<Ty> {
        let (name, place) = self.name()?;
        let lower = name.to_ascii_lowercase();
        // Names of types that only tools know are written in lower case.
        let is_lower = lower == name;
        let ty = match &*lower {
            "int" | "bool" | "false" | "true" | "float" | "null" | "void" => {
                self.arguments()?;
                Ty::Scalar
            }
            "string" => {
                self.arguments()?;
                Ty::AnyText
            }
            "mixed" => Ty::Unknown,
            "self" | "static" | "parent" if self.constant() => Ty::Unknown,
            "never" => Ty::Never,
            "object" => {
                if self.rest().starts_with('{') {
                    self.shape()?;
                }
                Ty::Unknown
            }
            "self" => {
                let arguments = self.arguments()?;
                self.context.own_class(arguments)
            }
            "static" => Ty::Static(self.arguments()?),
            "parent" => self.context.parent_class(),
            "array" | "iterable" | "list" | "non-empty-array" | "non-empty-list"
            | "associative-array"
                if is_lower || matches!(&*lower, "array" | "iterable") =>
            {
                if self.rest().starts_with('{') {
                    return Some(Ty::Shape(self.shape()?));
                }
                let mut arguments = self.arguments()?.into_iter();
                let (first, second) = (arguments.next(), arguments.next());
                match (first, second) {
                    (Some(key), Some(value)) => Ty::array(key, value),
                    (Some(value), None) => Ty::array(Ty::AnyText, value),
                    _ => Ty::any_array(),
                }
            }
            "class-string" | "interface-string" | "enum-string" | "trait-string" => {
                let mut arguments = self.arguments()?;
                Ty::ClassName(Box::new(match arguments.len() {
                    1 => arguments.remove(0),
                    _ => Ty::Unknown,
                }))
            }
            "callable" | "pure-callable" => self.callable()?,
            "scalar" if is_lower => Ty::AnyText.or(Ty::Scalar),
            name if is_lower && OTHER_SCALARS.contains(&name) => Ty::Scalar,
            _ if name.contains('-') => {
                let of = self.arguments()?.into_iter().next();
                if let Some(kind) = lower.strip_prefix("laravel-").and_then(related) {
                    return Some(Ty::Related((kind, Box::new(of.unwrap_or(Ty::Never)))));
                }
                let ends = |ends: &[&str]| ends.iter().any(|end| lower.ends_with(end));
                match () {
                    () if ends(&["-string", "-key"]) => Ty::AnyText,
                    () if ends(&["-int", "-resource", "-mask"]) => Ty::Scalar,
                    () => Ty::Unknown,
                }
            }
            _ => return self.class(name, place),
        };
        Some(ty)
    }

    /// Takes the constant of a class, or several with `*`.
    fn constant(&mut self) -> bool {
        if !self.take("::") {
            return false;
        }
        let rest = self.rest();
        let is_part = |letter: char| is_name_part(letter) || letter == '*';
        self.at += rest.find(|letter| !is_part(letter)).unwrap_or(rest.len());
        true
    }

    fn callable(&mut self) -> Option<Ty> {
        if !self.rest().starts_with('(') {
            return Some(Ty::Callable((Vec::new(), Box::new(Ty::Unknown))));
        }
        let parameters = self.parameters();
        let result = match self.take(":") {
            true => self.nested(Self::postfix)?,
            false => Ty::Unknown,
        };
        Some(Ty::Callable((parameters, Box::new(result))))
    }

    fn class(&mut self, name: &str, place: Span) -> Option<Ty> {
        let short = Name::of(name);
        let known = self.context.templates.len() + self.context.aliases.len();
        let _ = self.context.budget.spend(1 + known / 8);
        if let Some(scope) = self.context.template(short) {
            return Some(Ty::Parameter((scope, short)));
        }
        if self.context.aliases.contains(&short) {
            return Some(Ty::Unknown);
        }
        if self.context.has_more && !name.contains('\\') {
            self.mentions.push(Mention { place, class: None });
            self.arguments()?;
            return Some(Ty::unclear());
        }
        let class = self.context.imports.class(name);
        self.mentions.push(Mention { place, class });
        let class = class?;
        if self.constant() {
            return Some(Ty::Unknown);
        }
        if class == class_name("closure") && self.rest().starts_with('(') {
            return self.callable();
        }
        Some(Ty::Class((class, self.arguments()?)))
    }
}
