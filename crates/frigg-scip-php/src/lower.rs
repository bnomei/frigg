//! Lower PHP syntax to declaration facts and file-local spans for subsequent name resolution.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use frigg_scip::{Budget, Name};
use frigg_syntax::{Node, Tree};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::doc::{Doc, is_doc_comment};
use crate::facts::{
    Call, Chain, Class, ClassKind, Code, Constant, Declares, Function, Header, Member, Parameter,
    Signature, Space, TraitRule, Visibility,
};
use crate::laravel::is_vague;
use crate::names::{ClassAround, Context, Imports, is_relative_class, name_text};
use crate::project::Global;
use crate::syntax::{Kind, NodeExt, Span, is_declaration};
use crate::templates::{
    ALIASES, LIVEWIRE, Setup, SetupReader, USERS, VIEW_PATHS, is_file, values, view_name,
};
use crate::types::{MAX_SIZE, Scope, Ty, class_name};

const MAX_TEXT: usize = 200;

/// Bound both the number and length of return chains retained for cross-file inference.
const MAX_RETURNS: usize = 4;
const MAX_CALLS: usize = 16;

/// Laravel hooks whose concrete return values matter even with explicit signatures.
const SAYING: [&str; 5] = [
    "casts",
    "getFacadeAccessor",
    "newCollection",
    "newEloquentBuilder",
    "newFactory",
];

const SCOPE: &str = "Illuminate\\Database\\Eloquent\\Attributes\\Scope";

#[derive(Debug, Clone)]
pub(crate) struct ClassInfo {
    pub around: ClassAround,
    pub templates: Vec<(Scope, Name)>,
    pub aliases: Vec<Name>,
    pub has_more: bool,
}

/// Anonymous classes lack a name span but retain member spans.
#[derive(Debug, Default)]
pub(crate) struct ClassPlaces {
    pub name: Option<Span>,
    pub members: Vec<Span>,
}

#[derive(Default)]
pub(crate) struct Lowered {
    pub code: Code,
    /// Syntax node IDs map to indices in the file's declaration lists.
    pub classes: FxHashMap<usize, u32>,
    pub functions: FxHashMap<usize, u32>,
    pub infos: Vec<ClassInfo>,
    /// Import snapshots ordered by the first node where each applies.
    imports: Vec<(usize, Rc<Imports>)>,
    pub docs: FxHashMap<usize, Range<usize>>,
    /// Spans parallel the declaration lists in `code`.
    pub class_places: Vec<ClassPlaces>,
    pub function_places: Vec<Span>,
    pub constant_places: Vec<Span>,
    pub directive_places: Vec<Span>,
    /// Node IDs of strings returned by view getters in this tree, not render ownership.
    pub view_returns: Vec<u32>,
    declared: FxHashSet<Span>,
    unnamed: usize,
}

impl Lowered {
    pub(crate) fn declares(&self, place: Span) -> bool {
        self.declared.contains(&place)
    }

    pub(crate) fn imports_at(&self, node: Node<'_>) -> Option<&Rc<Imports>> {
        let after = self.imports.partition_point(|(id, _)| *id <= node.id());
        self.imports.get(after.checked_sub(1)?).map(|(_, at)| at)
    }
}

/// Extract a bounded literal without interpolation and normalize escaped backslashes.
pub(crate) fn literal<'s>(node: Node<'_>, source: &'s str) -> Option<Cow<'s, str>> {
    if !matches!(node.k(), Kind::String | Kind::Encapsed) {
        return None;
    }
    let mut parts = node.named_children();
    let text = match (parts.next(), parts.next()) {
        (None, _) => return Some(Cow::Borrowed("")),
        (Some(only), None) if only.k() == Kind::StringContent => only.text(source),
        // Escaped namespace separators split a class name into several syntax nodes.
        _ => {
            let text = node.text(source);
            let is_plain = node.named_children().all(|part| match part.k() {
                Kind::StringContent => true,
                Kind::Other => node.k() == Kind::String || part.text(source) == "\\\\",
                _ => false,
            });
            text.get(1..text.len().checked_sub(1)?)
                .filter(|_| is_plain)?
        }
    };
    (text.len() <= MAX_TEXT).then(|| {
        if text.contains("\\\\") {
            Cow::Owned(text.replace("\\\\", "\\"))
        } else {
            Cow::Borrowed(text)
        }
    })
}

pub(crate) fn is_identifier(text: &str) -> bool {
    let is_part = |letter: char| letter.is_alphanumeric() || letter == '_' || !letter.is_ascii();
    text.chars().all(is_part)
        && !text.starts_with(|first: char| first.is_ascii_digit())
        && !text.is_empty()
}

/// Original literal span without quotes, before escape normalization.
pub(crate) fn literal_place(node: Node<'_>) -> Span {
    let place = node.place();
    Span {
        start: place.start + 1,
        end: (place.end - 1).max(place.start + 1),
    }
}

pub(crate) fn is_by_reference(parameter: Node<'_>) -> bool {
    let name = parameter.field("name");
    parameter.field("reference_modifier").is_some()
        || name.is_some_and(|name| name.k() == Kind::ByRef)
}

/// Return the full variable node, including `$`.
pub(crate) fn parameter_name(node: Node<'_>) -> Option<Node<'_>> {
    let name = node.field("name")?;
    match name.k() {
        Kind::ByRef => name.part(Kind::VariableName),
        Kind::VariableName => Some(name),
        _ => None,
    }
}

/// Variable names omit the leading `$`.
pub(crate) fn variable<'s>(node: Node<'_>, source: &'s str) -> Option<&'s str> {
    if node.k() != Kind::VariableName {
        return None;
    }
    let text = source.get(node.byte_range())?;
    let name = text.strip_prefix('$').unwrap_or(text);
    (!name.is_empty()).then_some(name)
}

/// Docblock span and the end of any intervening plain comments.
type Comment = Option<(Range<usize>, usize)>;

struct Lowering<'c> {
    path: &'c str,
    source: &'c str,
    budget: &'c Budget,
    has_error: bool,
    /// A dynamic `class_alias` argument prevents exact alias lookup.
    has_unknown_alias: bool,
    out: Lowered,
}

pub(crate) fn lower(path: &str, tree: &Tree, source: &str, budget: &Budget) -> Lowered {
    let mut lowering = Lowering {
        path,
        source,
        budget,
        has_error: tree.root_node().has_error(),
        has_unknown_alias: false,
        out: Lowered::default(),
    };
    lowering.file(tree);
    if lowering.has_unknown_alias {
        lowering.possible_aliases(tree.root_node());
    }
    let mut lowered = lowering.out;
    let members = lowered
        .class_places
        .iter()
        .flat_map(|class| class.members.iter().copied());
    let classes = lowered.class_places.iter().filter_map(|class| class.name);
    let others = lowered
        .function_places
        .iter()
        .chain(&lowered.constant_places)
        .chain(&lowered.directive_places)
        .copied();
    lowered.declared = classes.chain(members).chain(others).collect();
    lowered
}

impl<'c> Lowering<'c> {
    fn file(&mut self, tree: &Tree) {
        let mut imports = Imports::new(None, self.source);
        let mut comment = None;
        let mut block_end = None;
        let mut has_changed = true;
        let mut current = Rc::new(Imports::default());
        let mut names_end = 0;
        let has_aliases = is_file(self.path, ALIASES);
        let has_views = is_file(self.path, VIEW_PATHS);
        let has_users = is_file(self.path, USERS);
        let has_livewire = is_file(self.path, LIVEWIRE);
        let is_config = has_aliases || has_views || has_users || has_livewire;
        let mut aliases_end = 0;
        for node in tree.root_node().descendants() {
            if node.start_byte() < names_end {
                continue;
            }
            if !self.budget.spend(1) {
                return;
            }
            if block_end.is_some_and(|end| node.start_byte() >= end) {
                block_end = None;
                imports = Imports::new(None, self.source);
                has_changed = true;
            }
            match node.k() {
                Kind::NamespaceDefinition => {
                    imports = Imports::new(node.field("name"), self.source);
                    block_end = node.field("body").map(|body| body.end_byte());
                    names_end = match node.field("body") {
                        Some(body) => body.start_byte(),
                        None => node.end_byte(),
                    };
                    has_changed = true;
                    continue;
                }
                Kind::NamespaceUse => {
                    imports.add(node, self.source, |_| {});
                    names_end = node.end_byte();
                    has_changed = true;
                    continue;
                }
                Kind::Comment => {
                    self.note_comment(node, &mut comment);
                    continue;
                }
                Kind::ClassDeclaration
                | Kind::InterfaceDeclaration
                | Kind::TraitDeclaration
                | Kind::EnumDeclaration
                | Kind::AnonymousClass
                | Kind::FunctionDefinition
                | Kind::ConstDeclaration
                | Kind::FunctionCall
                | Kind::MemberCall
                | Kind::ScopedCall => {}
                Kind::ArrayElement if is_config => {}
                Kind::Error => self.broken(node, &imports),
                _ if has_changed => {}
                _ => continue,
            }
            if has_changed {
                // Interleaved imports and statements retain a separate snapshot per change.
                if !self.budget.spend(imports.len() * 64) {
                    return;
                }
                current = Rc::new(imports.clone());
                self.out.imports.push((node.id(), current.clone()));
                has_changed = false;
            }
            let context = Context::new(self.budget, &current);
            let reader = SetupReader {
                path: self.path,
                source: self.source,
                context: &context,
                budget: self.budget,
            };
            match node.k() {
                Kind::FunctionCall => self.call(node, &context),
                Kind::MemberCall | Kind::ScopedCall => {
                    self.out.code.setups.extend(reader.read(node));
                    self.out.code.macros.extend(self.macro_name(node));
                    if let Some((name, place)) = self.blade_directive(node, &context) {
                        self.out.code.directives.push(name.into());
                        self.out.directive_places.push(place);
                    }
                }
                Kind::ArrayElement if is_config => {
                    let parts = node.parts();
                    let [key, value] = parts[..] else { continue };
                    let Some(key) = literal(key, self.source) else {
                        continue;
                    };
                    if key == "paths" && has_views {
                        self.out.code.setups.extend(reader.views("", Some(value)));
                    } else if key == "model" && has_users {
                        self.out.code.setups.push(reader.user(value));
                    } else if key == "class_namespace" && has_livewire {
                        let namespace = literal(value, self.source).unwrap_or_default();
                        self.out.code.setups.push(Setup::livewire(&namespace));
                    } else if key == "aliases" && has_aliases {
                        aliases_end = node.end_byte();
                    } else if node.start_byte() < aliases_end
                        && let Some(class) = self.class_value(value, &context)
                    {
                        self.out.code.aliases.push((class_name(&key), Some(class)));
                    }
                }
                Kind::ConstDeclaration => {
                    let is_member = node.parent().is_some_and(|parent| {
                        matches!(
                            parent.k(),
                            Kind::DeclarationList | Kind::EnumDeclarationList
                        )
                    });
                    if !is_member {
                        self.constants(node, &context);
                    }
                }
                Kind::FunctionDefinition => {
                    self.keep_comment(node, comment.take());
                    self.function(node, context);
                }
                Kind::ClassDeclaration
                | Kind::InterfaceDeclaration
                | Kind::TraitDeclaration
                | Kind::EnumDeclaration
                | Kind::AnonymousClass => {
                    self.keep_comment(node, comment.take());
                    self.class(node, context);
                }
                _ => {}
            }
        }
    }

    /// Recover declaration names from parser errors without treating them as complete.
    fn broken(&mut self, node: Node<'_>, imports: &Imports) {
        if node.parent().is_some_and(|around| around.is_error()) {
            return;
        }
        // Complete nested declarations still go through normal lowering.
        let mut start = node.start_byte();
        let complete = node.children().filter(|child| is_declaration(child.k()));
        let mut parts = Vec::new();
        for child in complete {
            parts.push(start..child.start_byte());
            start = child.end_byte();
        }
        parts.push(start..node.end_byte());
        for part in parts {
            let text = self.source.get(part).unwrap_or_default();
            if !self.budget.spend(1 + text.len() / 4) {
                return;
            }
            let mut before = "";
            for word in text.split(|letter: char| letter.is_whitespace() || letter == '&') {
                let of = match before {
                    "class" | "interface" | "trait" | "enum" => Some(Global::Class),
                    "function" => Some(Global::Function),
                    _ => None,
                };
                let is_part = |letter: char| letter.is_alphanumeric() || letter == '_';
                let name = word.split(|letter| !is_part(letter)).next();
                let name = name.filter(|name| !name.is_empty());
                if let (Some(of), Some(name)) = (of, name.and_then(|name| imports.declared(name))) {
                    self.out.code.broken.push((of, class_name(&name)));
                }
                if !word.is_empty() {
                    before = word;
                }
            }
        }
    }

    fn is_in_broken_class(&self, node: Node<'_>) -> bool {
        let mut around = std::iter::successors(node.parent(), |node| node.parent());
        around.any(|node| {
            let is_class = matches!(
                node.k(),
                Kind::ClassDeclaration
                    | Kind::InterfaceDeclaration
                    | Kind::TraitDeclaration
                    | Kind::EnumDeclaration
                    | Kind::AnonymousClass
            );
            !self.budget.spend(1) || is_class && node.has_error()
        })
    }

    fn is_blank(&self, place: Range<usize>) -> bool {
        let between = self.source.get(place);
        between.is_some_and(|between| between.trim_ascii().is_empty())
    }

    /// Plain comments do not detach a docblock from the following declaration.
    fn note_comment(&self, node: Node<'_>, comment: &mut Comment) {
        let place = node.byte_range();
        if is_doc_comment(node.text(self.source)) {
            *comment = Some((place.clone(), place.end));
        } else {
            let known = comment.take();
            let known = known.filter(|(_, end)| self.is_blank(*end..place.start));
            *comment = known.map(|(known, _)| (known, place.end));
        }
    }

    fn keep_comment(&mut self, node: Node<'_>, comment: Comment) {
        let name = node
            .field("name")
            .map_or(node.start_byte(), |name| name.start_byte());
        let inside = node
            .children()
            .take_while(|child| child.start_byte() < name);
        let inside = inside
            .filter(|child| child.k() == Kind::Comment && is_doc_comment(child.text(self.source)));
        let before = || {
            let (comment, end) = comment?;
            self.is_blank(end..node.start_byte()).then_some(comment)
        };
        if let Some(comment) = inside.last().map(|node| node.byte_range()).or_else(before) {
            self.out.docs.insert(node.id(), comment);
        }
    }

    fn comment(&self, node: Node<'_>) -> (&'c str, usize) {
        let place = self.out.docs.get(&node.id()).cloned().unwrap_or(0..0);
        (self.source.get(place.clone()).unwrap_or(""), place.start)
    }

    /// Distinguish unconditional, conditional and tool-only declarations.
    fn declares(&self, node: Node<'_>) -> Declares {
        let mut declares = Declares::Always;
        let mut inner = node;
        while let Some(node) = inner.parent().filter(|_| self.budget.spend(1)) {
            match node.k() {
                Kind::NamespaceDefinition | Kind::Statements => break,
                Kind::Compound | Kind::ExpressionStatement => {}
                Kind::If if node.field("body") == Some(inner) && self.is_false(node) => {
                    return Declares::Never;
                }
                _ => declares = Declares::Sometimes,
            }
            inner = node;
        }
        declares
    }

    fn is_false(&self, node: Node<'_>) -> bool {
        let value = node
            .field("condition")
            .and_then(|condition| condition.parts().pop());
        value.is_some_and(|value| {
            value.k() == Kind::Boolean && value.text(self.source).eq_ignore_ascii_case("false")
        })
    }

    fn is_in_function(&self, node: Node<'_>) -> bool {
        let mut around = std::iter::successors(node.parent(), |node| node.parent());
        around.any(|node| {
            let functions = [
                Kind::FunctionDefinition,
                Kind::MethodDeclaration,
                Kind::AnonymousFunction,
            ];
            !self.budget.spend(1) || functions.contains(&node.k())
        })
    }

    fn constants(&mut self, node: Node<'_>, context: &Context<'_>) {
        let declares = self.declares(node);
        for element in node.children() {
            if element.k() != Kind::ConstElement {
                continue;
            }
            let Some(name) = element.part(Kind::Name) else {
                continue;
            };
            if let Some(text) = context.imports.declared(name.text(self.source)) {
                let value = element.parts().into_iter().nth(1);
                self.out.constant_places.push(name.place());
                self.out.code.constants.push(Constant {
                    text: text.into(),
                    declares,
                    ty: value.and_then(|value| self.value_type(value, context)),
                });
            }
        }
    }

    /// Recognize runtime declarations through `define` and `class_alias`.
    fn call(&mut self, node: Node<'_>, context: &Context<'_>) {
        let Some(function) = node.field("function") else {
            return;
        };
        let name = function.text(self.source).trim_start_matches('\\');
        let is_define = name.eq_ignore_ascii_case("define");
        if !is_define && !name.eq_ignore_ascii_case("class_alias") {
            return;
        }
        let mut args = values(node.field("arguments"));
        let (Some(first), Some(second)) = (args.next(), args.next()) else {
            return;
        };
        if is_define {
            let Some(text) = literal(first, self.source) else {
                return;
            };
            self.out.constant_places.push(literal_place(first));
            self.out.code.constants.push(Constant {
                text: text.trim_start_matches('\\').into(),
                declares: self.declares(node),
                ty: self.value_type(second, context),
            });
            return;
        }
        // A function-local alias depends on a call that may never run.
        let class = self.class_value(first, context);
        let class = class.filter(|_| !self.is_in_function(node));
        match self.class_value(second, context) {
            Some(alias) => self.out.code.aliases.push((alias, class)),
            None => self.has_unknown_alias = true,
        }
    }

    fn macro_name(&self, node: Node<'_>) -> Option<Name> {
        let name = node.field("name")?.text(self.source);
        if !name.eq_ignore_ascii_case("macro") {
            return None;
        }
        let first = node.field("arguments")?.iter_parts().next()?;
        let text = literal(first.iter_parts().last()?, self.source)?;
        Some(class_name(&text))
    }

    fn blade_directive(&self, node: Node<'_>, context: &Context<'_>) -> Option<(String, Span)> {
        let scope = node.field("scope")?;
        let method = node.field("name")?.text(self.source);
        if !method.eq_ignore_ascii_case("directive") {
            return None;
        }
        let class = context.imports.class(scope.text(self.source))?;
        if class != class_name("Blade")
            && class != class_name("Illuminate\\Support\\Facades\\Blade")
        {
            return None;
        }
        let mut args = values(node.field("arguments"));
        let first = args.next()?;
        args.next()?;
        let name = literal(first, self.source)?;
        is_identifier(&name).then(|| (name.into_owned(), literal_place(first)))
    }

    /// A dynamic `class_alias` target makes any literal class name in the file a candidate.
    fn possible_aliases(&mut self, root: Node<'_>) {
        for node in root.descendants() {
            if !self.budget.spend(1) {
                return;
            }
            if let Some(text) = literal(node, self.source)
                && let name = text.trim_start_matches('\\')
                && name.split('\\').all(is_identifier)
            {
                self.out.code.aliases.push((class_name(name), None));
            }
        }
    }

    fn class_value(&self, node: Node<'_>, context: &Context<'_>) -> Option<Name> {
        match self.value_type(node, context)? {
            Ty::Text(text) => Some(text.class),
            Ty::ClassName(class) => match *class {
                Ty::Class((name, _)) => Some(name),
                _ => None,
            },
            _ => None,
        }
    }

    fn value_type(&self, node: Node<'_>, context: &Context<'_>) -> Option<Ty> {
        if let Some(text) = literal(node, self.source) {
            return Some(Ty::text(&text));
        }
        match node.k() {
            Kind::ClassConstant => {
                let parts = node.parts();
                let [class, name] = parts[..] else {
                    return None;
                };
                let is_name = name.text(self.source).eq_ignore_ascii_case("class");
                let ty = context.native_type(class, self.source);
                (is_name && matches!(ty, Ty::Class(_))).then(|| Ty::ClassName(Box::new(ty)))
            }
            Kind::New => new_class(node, self.source, context),
            Kind::Integer | Kind::Float | Kind::Boolean | Kind::Null => Some(Ty::Scalar),
            _ => None,
        }
    }

    fn function(&mut self, node: Node<'_>, mut context: Context<'_>) {
        let Some(name) = node.field("name") else {
            return;
        };
        let Some(text) = context.imports.declared(name.text(self.source)) else {
            return;
        };
        // A missing delimiter can make a method look like a free function.
        if self.has_error && self.is_in_broken_class(node) {
            let broken = (Global::Function, class_name(&text));
            return self.out.code.broken.push(broken);
        }
        let (comment, start) = self.comment(node);
        Doc::declare_templates(comment, Scope::Function, &mut context);
        let doc = Doc::parse(comment, start, &context);
        let function = Function {
            text: text.into(),
            declares: self.declares(node),
            signature: self.signature(node, doc, &context, &self.returned(node)),
        };
        let number = self.out.code.functions.len() as u32;
        self.out.functions.insert(node.id(), number);
        self.out.function_places.push(name.place());
        self.out.code.functions.push(function);
    }

    fn signature(
        &self,
        node: Node<'_>,
        mut doc: Doc<'_>,
        context: &Context<'_>,
        returned: &[Option<Node<'_>>],
    ) -> Signature {
        let native = node.field("return_type");
        let native = native.map(|ty| context.native_type(ty, self.source));
        let result = doc.result.take();
        let chains = self.chains(node, result.as_ref().or(native.as_ref()), returned, context);
        let inferred = match native.is_none() && result.is_none() {
            true => self.returned_type(returned, context),
            false => None,
        };
        let is_magic = node
            .field("name")
            .is_some_and(|name| name.text(self.source).eq_ignore_ascii_case("__call"));
        let passed_on = returned.iter().filter(|_| is_magic).filter_map(|value| {
            let value = (*value)?;
            let is_own = value.k() == Kind::MemberCall
                && value.field("object")?.text(self.source) == "$this";
            let name = value
                .field("name")
                .filter(|name| is_own && name.k() == Kind::Name)?;
            Some(class_name(name.text(self.source)))
        });
        Signature {
            inferred,
            gives_this: returned.iter().flatten().any(|value| self.is_this(*value)),
            passes_on: passed_on.collect(),
            native,
            doc: result,
            parameters: self.parameters(node, doc.parameters, doc.closure_this, context),
            templates: doc.templates,
            chains,
            default: None,
        }
    }

    /// Retain return chains only if all branches fit and the declaration needs refinement
    /// or a Laravel hook uses the concrete return value.
    fn chains(
        &self,
        method: Node<'_>,
        declared: Option<&Ty>,
        returned: &[Option<Node<'_>>],
        context: &Context<'_>,
    ) -> Vec<Chain> {
        let (Some(around), Some(name)) = (context.class, method.field("name")) else {
            return Vec::new();
        };
        let name = name.text(self.source);
        let is_saying = SAYING.iter().any(|own| name.eq_ignore_ascii_case(own));
        let is_open = declared.is_none_or(|declared| {
            *declared == Ty::Unknown || *declared == Ty::class(around.name) || is_vague(declared)
        });
        if !is_open && !is_saying || returned.len() > MAX_RETURNS {
            return Vec::new();
        }
        let chains = returned.iter().map(|value| match value {
            Some(value) => self.chain(*value, context),
            None => Some(Chain {
                start: Ty::Scalar,
                calls: Vec::new(),
            }),
        });
        let chains = chains.collect::<Option<Vec<_>>>().unwrap_or_default();
        let has_calls = chains.iter().any(|chain| !chain.calls.is_empty());
        match has_calls || is_saying {
            true => chains,
            false => Vec::new(),
        }
    }

    fn chain(&self, mut node: Node<'_>, context: &Context<'_>) -> Option<Chain> {
        let mut calls = Vec::new();
        let start = loop {
            if calls.len() > MAX_CALLS || !self.budget.spend(4) {
                return None;
            }
            let object = match node.k() {
                Kind::MemberCall => node.field("object")?,
                Kind::ScopedCall => node.field("scope")?,
                Kind::Parenthesized => {
                    node = node.iter_parts().last()?;
                    continue;
                }
                Kind::ArrayCreation => break self.casts(node, context),
                _ if node.text(self.source) == "$this" => break Ty::Static(Vec::new()),
                _ => break self.value_type(node, context)?,
            };
            calls.push(self.chained_call(node, context)?);
            if node.k() == Kind::ScopedCall {
                break match object.text(self.source) {
                    "static" | "self" => Ty::Static(Vec::new()),
                    "parent" => return None,
                    _ if object.k() == Kind::VariableName => return None,
                    _ => context.native_type(object, self.source),
                };
            }
            node = object;
        };
        calls.reverse();
        Some(Chain { start, calls })
    }

    fn chained_call(&self, node: Node<'_>, context: &Context<'_>) -> Option<Call> {
        let name = node.field("name").filter(|name| name.k() == Kind::Name)?;
        let mut arguments = Vec::new();
        for argument in node.field("arguments")?.parts() {
            if !self.budget.spend(4) || argument.k() != Kind::Argument {
                return None;
            }
            let name = argument.field("name");
            let value = argument
                .parts()
                .into_iter()
                .find(|part| Some(*part) != name)?;
            let ty = match value.k() {
                Kind::VariadicUnpacking => return None,
                Kind::AnonymousFunction | Kind::ArrowFunction => self.function_type(value, context),
                _ => self.value_type(value, context).unwrap_or(Ty::Unknown),
            };
            let name = name.map(|name| Name::of(name.text(self.source)));
            arguments.push((name, ty));
        }
        Some(Call {
            method: name.text(self.source).into(),
            arguments,
        })
    }

    fn function_type(&self, node: Node<'_>, context: &Context<'_>) -> Ty {
        let result = match (node.field("return_type"), node.field("body")) {
            (Some(ty), _) => Some(context.native_type(ty, self.source)),
            (None, Some(body)) if node.k() == Kind::ArrowFunction => self.value_type(body, context),
            _ => None,
        };
        Ty::Callable((Vec::new(), Box::new(result.unwrap_or(Ty::Unknown))))
    }

    /// Map Eloquent column names to custom cast classes or built-in value types.
    fn casts(&self, list: Node<'_>, context: &Context<'_>) -> Ty {
        let mut casts = Vec::new();
        for element in list.parts() {
            let parts = element.parts();
            let [key, value] = parts[..] else { continue };
            if !self.budget.spend(4) {
                break;
            }
            let Some(key) = literal(key, self.source) else {
                continue;
            };
            let value = match value.k() {
                // `Name::class.':argument'`
                Kind::Binary => value.field("left").unwrap_or(value),
                _ => value,
            };
            let ty = match literal(value, self.source) {
                Some(text) => match text.split(':').next().unwrap_or_default() {
                    "date" | "datetime" | "custom_datetime" => {
                        Ty::class(class_name("Illuminate\\Support\\Carbon"))
                    }
                    "immutable_date" | "immutable_datetime" | "immutable_custom_datetime" => {
                        Ty::class(class_name("Carbon\\CarbonImmutable"))
                    }
                    "collection" => Ty::class(class_name("Illuminate\\Support\\Collection")),
                    class if class.contains('\\') => Ty::text(class),
                    "object" | "encrypted" => Ty::Unknown,
                    "array" | "json" => Ty::any_array(),
                    _ => Ty::Scalar,
                },
                None => self.value_type(value, context).unwrap_or(Ty::Unknown),
            };
            casts.push((Name::of(&key), ty));
        }
        // Prioritize class-valued casts when truncating large mappings.
        casts.sort_by_key(|(_, ty)| ty.is_plain());
        let mut size = 1;
        casts.retain(|(_, ty)| {
            size += ty.size();
            size <= MAX_SIZE
        });
        Ty::Shape(casts)
    }

    fn attributes(&self, node: Node<'_>, context: &Context<'_>) -> Vec<(Name, Name)> {
        let lists = node.children();
        let lists = lists.filter(|child| child.k() == Kind::AttributeList);
        let groups = lists.flat_map(|list| list.children());
        let attributes = groups.flat_map(|group| group.children());
        let attributes = attributes.filter(|part| part.k() == Kind::Attribute);
        let attributes = attributes.take_while(|_| self.budget.spend(4));
        let attributes = attributes.filter_map(|attribute| {
            let name = attribute.parts().into_iter().next()?;
            let Ty::Class((name, _)) = context.native_type(name, self.source) else {
                return None;
            };
            let arguments = attribute.field("parameters").into_iter();
            let first = arguments.flat_map(NodeExt::iter_parts).next();
            let class =
                first.and_then(|first| self.class_value(first.iter_parts().last()?, context));
            // An attribute without a class argument still identifies the hook.
            Some((name, class.unwrap_or(name)))
        });
        attributes.collect()
    }

    fn parameters(
        &self,
        node: Node<'_>,
        docs: Vec<(&str, Ty)>,
        closures: Vec<(&str, Ty)>,
        context: &Context<'_>,
    ) -> Vec<Parameter> {
        let mut docs = docs.into_iter().collect::<FxHashMap<_, _>>();
        let mut closures = closures.into_iter().collect::<FxHashMap<_, _>>();
        let mut parameters = Vec::new();
        let mut comment = None;
        for node in node
            .field("parameters")
            .into_iter()
            .flat_map(|all| all.children())
        {
            let kind = node.k();
            match kind {
                Kind::Comment => comment = Some(node),
                Kind::SimpleParameter | Kind::VariadicParameter | Kind::PropertyPromotion => {
                    let name = parameter_name(node).and_then(|name| variable(name, self.source));
                    let Some(name) = name else { continue };
                    if !self.budget.spend(1) {
                        break;
                    }
                    let native = node.field("type");
                    let own = comment.take().and_then(|comment: Node<'_>| {
                        let doc = Doc::parse(comment.text(self.source), 0, context);
                        doc.variables.into_iter().next().map(|(_, ty)| ty)
                    });
                    let default = node.field("default_value");
                    parameters.push(Parameter {
                        native: native.map(|ty| context.native_type(ty, self.source)),
                        doc: docs.remove(name).or(own),
                        default: default
                            .map(|value| self.value_type(value, context).unwrap_or(Ty::Unknown)),
                        is_null: default.is_some_and(|value| value.k() == Kind::Null),
                        closure_this: closures.remove(name),
                        name: Name::of(name),
                        is_promoted: kind == Kind::PropertyPromotion,
                        is_variadic: kind == Kind::VariadicParameter,
                        is_reference: is_by_reference(node),
                    });
                }
                _ => {}
            }
        }
        parameters
    }

    /// Exclude nested declarations and generators from ordinary return inference.
    fn returned<'t>(&self, function: Node<'t>) -> Vec<Option<Node<'t>>> {
        let mut found = Vec::new();
        let mut skip = 0;
        let body = function.field("body").map(|body| body.descendants());
        // Nested functions can charge overlapping descendant ranges.
        let body = body.filter(|body| self.budget.spend(body.len()));
        for node in body.into_iter().flatten() {
            if node.start_byte() < skip {
                continue;
            }
            match node.k() {
                Kind::AnonymousFunction
                | Kind::ArrowFunction
                | Kind::AnonymousClass
                | Kind::FunctionDefinition
                | Kind::ClassDeclaration => skip = node.end_byte(),
                Kind::Yield => return Vec::new(),
                Kind::Return => found.push(node.parts().into_iter().next()),
                _ => {}
            }
        }
        found
    }

    fn is_this(&self, value: Node<'_>) -> bool {
        match value.k() {
            Kind::VariableName => value.text(self.source) == "$this",
            Kind::Conditional => ["body", "alternative"].iter().any(|name| {
                let part = value.field(name);
                part.is_some_and(|part| part.text(self.source) == "$this")
            }),
            _ => false,
        }
    }

    /// Infer a return type only when every return has a statically known value type.
    fn returned_type(&self, returned: &[Option<Node<'_>>], context: &Context<'_>) -> Option<Ty> {
        let mut found = Ty::Never;
        for value in returned {
            let ty = match value {
                None => Ty::Scalar,
                Some(value) if value.text(self.source) == "$this" => Ty::Static(Vec::new()),
                Some(value) => self.value_type(*value, context)?,
            };
            found = found.or(ty);
        }
        (!returned.is_empty()).then_some(found)
    }

    fn class(&mut self, node: Node<'_>, mut context: Context<'_>) {
        let number = self.out.code.classes.len() as u32;
        let kind = match node.k() {
            Kind::InterfaceDeclaration => ClassKind::Interface,
            Kind::TraitDeclaration => ClassKind::Trait,
            Kind::EnumDeclaration => ClassKind::Enum,
            _ => ClassKind::Class,
        };
        let name_node = node
            .field("name")
            .filter(|_| node.k() != Kind::AnonymousClass);
        let text = name_node.and_then(|name| context.imports.declared(name.text(self.source)));
        let name = match &text {
            Some(text) => class_name(text),
            None if node.k() == Kind::AnonymousClass => {
                self.out.unnamed += 1;
                Name::of(&format!("@{}:{}", self.path, self.out.unnamed))
            }
            None => return,
        };
        let list = |clause: Option<Node<'_>>| {
            let names = clause.into_iter().flat_map(NodeExt::parts);
            let types = names.map(|name| context.native_type(name, self.source));
            let types = types.filter(|ty| matches!(ty, Ty::Class(_)));
            types.collect::<Vec<_>>()
        };
        let base = node.part(Kind::BaseClause);
        let mut parents = list(base);
        if kind != ClassKind::Interface {
            parents.truncate(1);
        }
        let mut interfaces = list(node.part(Kind::InterfaceClause));
        let parent = match parents.first() {
            Some(Ty::Class((parent, _))) if kind == ClassKind::Class => Some(*parent),
            _ => None,
        };
        let has_filament_parent = parent.is_some()
            && base.is_some_and(|base| {
                let [name] = base.parts()[..] else {
                    return false;
                };
                let Some(full) = context.imports.full_class(&name_text(name, self.source)) else {
                    return false;
                };
                full.split_once('\\')
                    .is_some_and(|(root, _)| root.eq_ignore_ascii_case("Filament"))
            });
        if kind == ClassKind::Enum {
            let is_backed = node.part(Kind::PrimitiveType).is_some();
            interfaces.push(Ty::of_php(if is_backed {
                "backedenum"
            } else {
                "unitenum"
            }));
        }

        let (comment, start) = self.comment(node);
        let around = ClassAround {
            name,
            parent,
            is_trait: kind == ClassKind::Trait,
        };
        context.class = Some(around);
        Doc::declare_templates(comment, Scope::Class, &mut context);
        let doc = Doc::parse(comment, start, &context);
        for ty in &doc.parents {
            self.add_arguments(&mut parents, ty);
            self.add_arguments(&mut interfaces, ty);
        }
        self.out.classes.insert(node.id(), number);
        self.out.infos.push(ClassInfo {
            around,
            templates: context.templates.clone(),
            aliases: context.aliases.clone(),
            has_more: context.has_more,
        });
        let mut places = ClassPlaces {
            name: name_node.map(NodeExt::place),
            members: Vec::new(),
        };
        let mut class = Class {
            text: text.unwrap_or_default().into(),
            declares: self.declares(node),
            header: Header {
                name,
                kind,
                templates: doc.templates,
                parents,
                has_filament_parent,
                interfaces,
                traits: Vec::new(),
                rules: Vec::new(),
                attributes: self.attributes(node, &context),
                mixins: doc.mixins,
                has_doc_members: !doc.members.is_empty(),
                is_broken: node.has_error(),
            },
            members: Vec::new(),
        };
        self.members(node, &mut class, &mut places, &context);
        for ty in &doc.traits {
            self.add_arguments(&mut class.header.traits, ty);
        }
        for member in doc.members {
            places.members.push(member.place);
            class.members.push(Member {
                space: if member.is_method {
                    Space::Method
                } else {
                    Space::Property
                },
                text: member.name.into(),
                is_static: false,
                visibility: Visibility::Public,
                is_abstract: false,
                is_doc: true,
                is_case: false,
                is_scope: false,
                signature: Signature {
                    doc: member.ty,
                    ..Signature::default()
                },
            });
        }
        self.out.code.classes.push(class);
        self.out.class_places.push(places);
    }

    /// Apply PHPDoc generic arguments to matching native parent declarations.
    fn add_arguments(&self, types: &mut [Ty], from: &Ty) {
        let Ty::Class((name, from)) = from else {
            return;
        };
        if !self.budget.spend(types.len()) {
            return;
        }
        for ty in types {
            if let Ty::Class((known, arguments)) = ty
                && known == name
            {
                arguments.clone_from(from);
            }
        }
    }

    fn members(
        &mut self,
        node: Node<'_>,
        class: &mut Class,
        places: &mut ClassPlaces,
        context: &Context<'_>,
    ) {
        let mut comment = None;
        let mut out = |member: Option<(Span, Member)>| {
            if let Some((place, member)) = member {
                places.members.push(place);
                class.members.push(member);
            }
        };
        let header = &mut class.header;
        let body = node
            .field("body")
            .or_else(|| node.part(Kind::DeclarationList));
        for node in body.into_iter().flat_map(|body| body.children()) {
            if node.k() == Kind::Comment {
                self.note_comment(node, &mut comment);
                continue;
            }
            if !matches!(
                node.k(),
                Kind::MethodDeclaration
                    | Kind::PropertyDeclaration
                    | Kind::ConstDeclaration
                    | Kind::EnumCase
                    | Kind::UseDeclaration
            ) {
                continue;
            }
            self.keep_comment(node, comment.take());
            match node.k() {
                Kind::MethodDeclaration => {
                    let name = node.field("name").filter(|_| header.is_broken);
                    if let Some(name) = name
                        && node.part(Kind::VisibilityModifier).is_none()
                        && let Some(name) = context.imports.declared(name.text(self.source))
                    {
                        // A missing class terminator can make a free function look like a method.
                        let broken = (Global::Function, class_name(&name));
                        self.out.code.broken.push(broken);
                    }
                    self.method(node, header.kind, context.clone(), &mut out);
                }
                Kind::PropertyDeclaration => self.properties(node, context, &mut out),
                Kind::ConstDeclaration => {
                    let native = node.field("type");
                    let native = native.map(|ty| context.native_type(ty, self.source));
                    let modifiers = self.modifiers(node);
                    for element in node.children() {
                        if element.k() != Kind::ConstElement {
                            continue;
                        }
                        let parts = element.parts();
                        let Some(name) = parts.first() else { continue };
                        let value = parts.get(1);
                        out(self.member(modifiers, Space::Constant, *name, {
                            Signature {
                                native: native.clone(),
                                inferred: value.and_then(|v| self.value_type(*v, context)),
                                ..Signature::default()
                            }
                        }));
                    }
                }
                Kind::EnumCase => {
                    let signature = Signature {
                        native: Some(Ty::class(header.name)),
                        ..Signature::default()
                    };
                    let modifiers = self.modifiers(node);
                    let member = node
                        .field("name")
                        .and_then(|name| self.member(modifiers, Space::Constant, name, signature));
                    out(member.map(|(place, member)| {
                        (
                            place,
                            Member {
                                is_case: true,
                                ..member
                            },
                        )
                    }));
                }
                _ => {
                    let (comment, start) = self.comment(node);
                    let doc = Doc::parse(comment, start, context);
                    self.traits(node, header, context);
                    for ty in &doc.traits {
                        self.add_arguments(&mut header.traits, ty);
                    }
                }
            }
        }
    }

    /// Members declared together share modifiers, so parse them once per declaration.
    fn modifiers(&self, node: Node<'_>) -> (Visibility, bool) {
        let mut words = node.children();
        // Asymmetric `private(set)` does not limit read access.
        let visibility = words.find(|word| {
            word.k() == Kind::VisibilityModifier && !word.text(self.source).ends_with(')')
        });
        let visibility = visibility.map(|word| self.visibility(word));
        let is_static = node.part(Kind::StaticModifier).is_some();
        (visibility.unwrap_or(Visibility::Public), is_static)
    }

    fn visibility(&self, word: Node<'_>) -> Visibility {
        match &*word.text(self.source).to_ascii_lowercase() {
            "private" => Visibility::Private,
            "protected" => Visibility::Protected,
            _ => Visibility::Public,
        }
    }

    fn member(
        &self,
        (visibility, is_static): (Visibility, bool),
        space: Space,
        name: Node<'_>,
        signature: Signature,
    ) -> Option<(Span, Member)> {
        let text = variable(name, self.source)
            .unwrap_or_else(|| self.source.get(name.byte_range()).unwrap_or_default());
        if text.is_empty() {
            return None;
        }
        let member = Member {
            space,
            text: text.into(),
            is_static,
            visibility,
            is_abstract: false,
            is_doc: false,
            is_case: false,
            is_scope: false,
            signature,
        };
        Some((name.place(), member))
    }

    fn method(
        &mut self,
        node: Node<'_>,
        kind: ClassKind,
        mut context: Context<'_>,
        out: &mut impl FnMut(Option<(Span, Member)>),
    ) {
        let Some(name) = node.field("name") else {
            return;
        };
        let (comment, start) = self.comment(node);
        Doc::declare_templates(comment, Scope::Function, &mut context);
        let doc = Doc::parse(comment, start, &context);
        let returned = self.returned(node);
        let signature = self.signature(node, doc, &context, &returned);
        let modifiers = self.modifiers(node);
        // Match getView() and getPdfView(), but not getPreview() or arbitrary string returns.
        if kind == ClassKind::Class
            && modifiers == (Visibility::Public, false)
            && signature.parameters.is_empty()
            && signature.native == Some(Ty::AnyText)
            && let Some(rest) = name.text(self.source).strip_prefix("get")
            && rest.starts_with(|first: char| first.is_ascii_uppercase())
            && rest.ends_with("View")
            && !node.has_error()
        {
            for value in returned.iter().flatten() {
                if matches!(value.k(), Kind::String | Kind::Encapsed) {
                    self.out.view_returns.push(value.id() as u32);
                }
            }
        }
        // Only a returned view establishes ownership, not a helper call or nested closure.
        if kind == ClassKind::Class
            && name.text(self.source).eq_ignore_ascii_case("render")
            && modifiers == (Visibility::Public, false)
            && let Some(class) = context.class
        {
            for mut value in returned.into_iter().flatten() {
                // Livewire's layout macros return the same view. Follow only their receiver.
                for _ in 0..MAX_CALLS {
                    if value.k() == Kind::MemberCall
                        && self.budget.spend(4)
                        && let Some(method) = value.field("name")
                        && method.k() == Kind::Name
                        && matches!(method.text(self.source), "extends" | "section")
                        && let Some(object) = value.field("object")
                    {
                        value = object;
                    } else {
                        break;
                    }
                }
                if value.k() == Kind::FunctionCall
                    && let Some(function) = value.field("function")
                    && let Some(function) = context.imports.function(function.text(self.source))
                    && function.fallback.unwrap_or(function.name) == class_name("view")
                    && let Some(first) = values(value.field("arguments")).next()
                    && let Some(view) = literal(first, self.source)
                {
                    self.out.code.renders.push((class.name, view_name(&view)));
                }
            }
        }
        if name.text(self.source).eq_ignore_ascii_case("__construct") {
            let parameters = node.field("parameters").into_iter();
            let parameters = parameters.flat_map(|all| all.children()).filter(|node| {
                let name = parameter_name(*node).and_then(|name| variable(name, self.source));
                name.is_some()
            });
            for (node, parameter) in parameters.zip(&signature.parameters) {
                let name = parameter_name(node).filter(|_| parameter.is_promoted);
                let own = Signature {
                    native: parameter.native.clone(),
                    doc: parameter.doc.clone(),
                    ..Signature::default()
                };
                let modifiers = self.modifiers(node);
                out(name.and_then(|name| self.member(modifiers, Space::Property, name, own)));
            }
        }
        let is_abstract = kind != ClassKind::Interface && node.field("body").is_none();
        let attributes = self.attributes(node, &context);
        let is_scope = attributes
            .iter()
            .any(|(name, _)| *name == class_name(SCOPE));
        let member = self.member(modifiers, Space::Method, name, signature);
        out(member.map(|(place, member)| {
            (
                place,
                Member {
                    is_abstract,
                    is_scope,
                    ..member
                },
            )
        }));
    }

    fn properties(
        &mut self,
        node: Node<'_>,
        context: &Context<'_>,
        out: &mut impl FnMut(Option<(Span, Member)>),
    ) {
        let native = node.field("type");
        let native = native.map(|ty| context.native_type(ty, self.source));
        let (comment, start) = self.comment(node);
        let doc = Doc::parse(comment, start, context);
        let modifiers = self.modifiers(node);
        for element in node.children() {
            let work = 1 + doc.variables.len() / 8;
            if element.k() != Kind::PropertyElement || !self.budget.spend(work) {
                continue;
            }
            let name_node = element.field("name");
            let Some(name) = name_node.and_then(|name| variable(name, self.source)) else {
                continue;
            };
            let mut types = doc.variables.iter();
            let doc = types.find(|(known, _)| known.is_empty() || *known == name);
            let default = element.field("default_value");
            let default = default.and_then(|value| match value.k() {
                Kind::ArrayCreation if name == "casts" => Some(self.casts(value, context)),
                Kind::ClassConstant | Kind::String => self.value_type(value, context),
                _ => None,
            });
            let signature = Signature {
                native: native.clone(),
                doc: doc.map(|(_, ty)| ty.clone()),
                // Only qualified string defaults provide evidence of a class name.
                default: default.filter(|ty| !matches!(ty, Ty::Text(text) if !text.is_qualified)),
                ..Signature::default()
            };
            out(name_node.and_then(|name| self.member(modifiers, Space::Property, name, signature)));
        }
    }

    fn traits(&mut self, node: Node<'_>, header: &mut Header, context: &Context<'_>) {
        let class = |node: Node<'_>| match context.native_type(node, self.source) {
            Ty::Class((name, _)) => Some(name),
            _ => None,
        };
        for part in node.parts() {
            if part.k() != Kind::UseList {
                header.traits.extend(class(part).map(Ty::class));
                continue;
            }
            for rule in part.parts() {
                if !matches!(rule.k(), Kind::UseAs | Kind::UseInsteadOf) {
                    continue;
                }
                let parts = rule.parts();
                let Some((method, rest)) = parts.split_first() else {
                    continue;
                };
                let (of, method) = match method.k() {
                    Kind::ClassConstant => match method.parts()[..] {
                        [of, method] => (class(of), method),
                        _ => continue,
                    },
                    _ => (None, *method),
                };
                let name = |node: Node<'_>| class_name(node.text(self.source));
                let is_instead = rule.k() == Kind::UseInsteadOf;
                let rest = rest.iter().copied();
                header.rules.push(TraitRule {
                    of,
                    method: name(method),
                    alias: match is_instead {
                        true => None,
                        false => rest.clone().find(|node| node.k() == Kind::Name).map(name),
                    },
                    visibility: rule
                        .part(Kind::VisibilityModifier)
                        .map(|word| self.visibility(word)),
                    instead_of: match is_instead {
                        true => rest.filter_map(class).collect(),
                        false => Vec::new(),
                    },
                });
            }
        }
    }
}

fn new_class(node: Node<'_>, source: &str, context: &Context<'_>) -> Option<Ty> {
    let class = node.parts().into_iter().next()?;
    match class.k() {
        Kind::Name if is_relative_class(class.text(source)) => {}
        Kind::Name | Kind::QualifiedName | Kind::RelativeName => {}
        _ => return None,
    }
    let ty = context.native_type(class, source);
    matches!(ty, Ty::Class(_) | Ty::Static(_) | Ty::Own).then_some(ty)
}
