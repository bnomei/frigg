//! Reads the declarations of a file from its tree.

use std::ops::Range;
use std::rc::Rc;

use frigg_scip::{Budget, Name};
use frigg_syntax::{Node, Tree};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::doc::Doc;
use crate::facts::{
    Class, ClassKind, Code, Constant, Declares, Function, Header, Member, Parameter, Signature,
    Space, TraitRule, Visibility,
};
use crate::names::{ClassAround, Context, Imports, is_relative_class};
use crate::project::Global;
use crate::syntax::{Kind, NodeExt, Span, is_declaration};
use crate::templates::{ALIASES, SetupReader, VIEW_PATHS, is_file};
use crate::types::{Scope, Ty, class_name};

/// The longest text whose content is kept.
const MAX_TEXT: usize = 200;

/// What a class knows besides its facts, for the names inside of it.
#[derive(Debug, Clone)]
pub(crate) struct ClassInfo {
    pub around: ClassAround,
    pub templates: Vec<(Scope, Name)>,
    pub aliases: Vec<Name>,
    pub has_more: bool,
}

/// Where the names of a class and of its members are. A class without a name has no place.
#[derive(Debug, Default)]
pub(crate) struct ClassPlaces {
    pub name: Option<Span>,
    pub members: Vec<Span>,
}

/// The declarations of a file, and which nodes they come from.
#[derive(Default)]
pub(crate) struct Lowered {
    pub code: Code,
    /// Numbers of classes by the node that declares them.
    pub classes: FxHashMap<usize, u32>,
    pub functions: FxHashMap<usize, u32>,
    pub infos: Vec<ClassInfo>,
    /// Imports by the node from which on they apply, in the order of the nodes.
    imports: Vec<(usize, Rc<Imports>)>,
    /// Comments by the node of the declaration that they belong to.
    pub docs: FxHashMap<usize, Range<usize>>,
    /// Places of names, in the order of the declarations.
    pub class_places: Vec<ClassPlaces>,
    pub function_places: Vec<Span>,
    pub constant_places: Vec<Span>,
    /// All of these places.
    declared: FxHashSet<Span>,
    /// How many classes without a name there are.
    unnamed: usize,
}

impl Lowered {
    /// Whether a name is one that the file declares here.
    pub(crate) fn declares(&self, place: Span) -> bool {
        self.declared.contains(&place)
    }

    /// The imports that apply to a node.
    pub(crate) fn imports_at(&self, node: Node<'_>) -> Option<&Rc<Imports>> {
        let after = self.imports.partition_point(|(id, _)| *id <= node.id());
        self.imports.get(after.checked_sub(1)?).map(|(_, at)| at)
    }
}

/// The text of a node that spells out a text without any escapes.
pub(crate) fn literal(node: Node<'_>, source: &str) -> Option<String> {
    if !matches!(node.k(), Kind::String | Kind::Encapsed) {
        return None;
    }
    let mut parts = node.named_children();
    let text = match (parts.next(), parts.next()) {
        (None, _) => return Some(String::new()),
        (Some(only), None) if only.k() == Kind::StringContent => only.text(source),
        // `'App\\Name'` has an escape in the middle.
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
    (text.len() <= MAX_TEXT).then(|| text.replace("\\\\", "\\"))
}

/// Whether a text could be the name of something in PHP.
fn is_identifier(text: &str) -> bool {
    let is_part = |letter: char| letter.is_alphanumeric() || letter == '_' || !letter.is_ascii();
    text.chars().all(is_part)
        && !text.starts_with(|first: char| first.is_ascii_digit())
        && !text.is_empty()
}

/// Where the text of a [`literal`] is, without the quotes.
pub(crate) fn literal_place(node: Node<'_>) -> Span {
    let place = node.place();
    Span {
        start: place.start + 1,
        end: (place.end - 1).max(place.start + 1),
    }
}

/// Whether a parameter is a reference to what the caller has.
pub(crate) fn is_by_reference(parameter: Node<'_>) -> bool {
    let name = parameter.field("name");
    parameter.field("reference_modifier").is_some()
        || name.is_some_and(|name| name.k() == Kind::ByRef)
}

/// What a parameter declares: its name, and the node of the name with `$`.
pub(crate) fn parameter_name(node: Node<'_>) -> Option<Node<'_>> {
    let name = node.field("name")?;
    match name.k() {
        Kind::ByRef => name.part(Kind::VariableName),
        Kind::VariableName => Some(name),
        _ => None,
    }
}

/// The name of a variable without `$`.
pub(crate) fn variable<'s>(node: Node<'_>, source: &'s str) -> Option<&'s str> {
    if node.k() != Kind::VariableName {
        return None;
    }
    let text = source.get(node.byte_range())?;
    let name = text.strip_prefix('$').unwrap_or(text);
    (!name.is_empty()).then_some(name)
}

/// The comment in front of a declaration.
type Comment = Option<Range<usize>>;

struct Lowering<'c> {
    path: &'c str,
    source: &'c str,
    budget: &'c Budget,
    /// Whether some of the file could not be read.
    has_error: bool,
    /// Whether a class gets a second name that the code does not spell out.
    has_unknown_alias: bool,
    out: Lowered,
}

/// Reads all declarations of a file.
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
        .copied();
    lowered.declared = classes.chain(members).chain(others).collect();
    lowered
}

impl<'c> Lowering<'c> {
    fn file(&mut self, tree: &Tree) {
        let mut imports = Imports::new(None, self.source);
        let mut comment = None;
        // Where the block of a namespace ends.
        let mut block_end = None;
        let mut has_changed = true;
        let mut current = Rc::new(Imports::default());
        // Where the names of a `use` statement or a namespace end.
        let mut names_end = 0;
        let has_aliases = is_file(self.path, ALIASES);
        let has_views = is_file(self.path, VIEW_PATHS);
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
                    if node.text(self.source).starts_with("/**") {
                        comment = Some(node.byte_range());
                    }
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
                Kind::ArrayElement if has_aliases || has_views => {}
                Kind::Error => self.broken(node, &imports),
                _ if has_changed => {}
                _ => continue,
            }
            if has_changed {
                // They are copied each time that code comes between them, and all copies stay.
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
                }
                Kind::ArrayElement if has_aliases || has_views => {
                    let parts = node.parts();
                    let [key, value] = parts[..] else { continue };
                    let Some(key) = literal(key, self.source) else {
                        continue;
                    };
                    if key == "paths" && has_views {
                        self.out.code.setups.extend(reader.views("", Some(value)));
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
                    self.keep_comment(node, &comment);
                    self.function(node, context);
                }
                Kind::ClassDeclaration
                | Kind::InterfaceDeclaration
                | Kind::TraitDeclaration
                | Kind::EnumDeclaration
                | Kind::AnonymousClass => {
                    self.keep_comment(node, &comment);
                    self.class(node, context);
                }
                _ => {}
            }
        }
    }

    /// Finds what is declared in code that could not be read, such as a class while somebody types
    /// in it.
    fn broken(&mut self, node: Node<'_>, imports: &Imports) {
        if node.parent().is_some_and(|around| around.is_error()) {
            return;
        }
        // What is complete inside of it is declared as usual.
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

    /// Whether something is in a class that could not be read completely.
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

    /// Remembers the comment for a declaration if nothing is between them.
    fn keep_comment(&mut self, node: Node<'_>, comment: &Comment) {
        let name = node
            .field("name")
            .map_or(node.start_byte(), |name| name.start_byte());
        let inside = node
            .children()
            .take_while(|child| child.start_byte() < name);
        let inside = inside.filter(|child| {
            child.k() == Kind::Comment && child.text(self.source).starts_with("/**")
        });
        let before = || {
            let comment = comment.clone()?;
            let between = self.source.get(comment.end..node.start_byte())?;
            between.trim().is_empty().then_some(comment)
        };
        if let Some(comment) = inside.last().map(|node| node.byte_range()).or_else(before) {
            self.out.docs.insert(node.id(), comment);
        }
    }

    /// The comment of a declaration, and where it starts.
    fn comment(&self, node: Node<'_>) -> (&'c str, usize) {
        let place = self.out.docs.get(&node.id()).cloned().unwrap_or(0..0);
        (self.source.get(place.clone()).unwrap_or(""), place.start)
    }

    /// Whether something runs whenever the file does.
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

    /// Whether the condition of an `if` is `false`.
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

    /// `define` and `class_alias` declare something too.
    fn call(&mut self, node: Node<'_>, context: &Context<'_>) {
        let Some(function) = node.field("function") else {
            return;
        };
        let name = function.text(self.source).trim_start_matches('\\');
        let is_define = name.eq_ignore_ascii_case("define");
        if !is_define && !name.eq_ignore_ascii_case("class_alias") {
            return;
        }
        let values = node.field("arguments").into_iter().flat_map(NodeExt::parts);
        let values = values.filter_map(|argument| argument.parts().into_iter().last());
        let values = values.take(2).collect::<Vec<_>>();
        let [first, second] = values[..] else { return };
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
        // A function gives the name only when something calls it, as a test does for its own use.
        let class = self.class_value(first, context);
        let class = class.filter(|_| !self.is_in_function(node));
        match self.class_value(second, context) {
            Some(alias) => self.out.code.aliases.push((alias, class)),
            None => self.has_unknown_alias = true,
        }
    }

    /// Any text of the file can be the name that a class gets with a variable in `class_alias`.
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

    /// The class that `Some::class` or a text names.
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

    /// The type of a value that is written without any names of variables.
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
        // It is a method if only a bracket is missing in front of it.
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
            signature: self.signature(node, doc, &context),
        };
        let number = self.out.code.functions.len() as u32;
        self.out.functions.insert(node.id(), number);
        self.out.function_places.push(name.place());
        self.out.code.functions.push(function);
    }

    fn signature(&self, node: Node<'_>, mut doc: Doc<'_>, context: &Context<'_>) -> Signature {
        let native = node.field("return_type");
        let native = native.map(|ty| context.native_type(ty, self.source));
        let result = doc.result.take();
        let returned = self.returned(node);
        let inferred = match native.is_none() && result.is_none() {
            true => self.returned_type(&returned, context),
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
        }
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
                        is_variadic: kind == Kind::VariadicParameter,
                        is_reference: is_by_reference(node),
                    });
                }
                _ => {}
            }
        }
        parameters
    }

    /// The values that a function returns. Generators return nothing here.
    fn returned<'t>(&self, function: Node<'t>) -> Vec<Option<Node<'t>>> {
        let mut found = Vec::new();
        let mut skip = 0;
        let body = function.field("body").map(|body| body.descendants());
        // Functions can be inside of each other, and each looks at all that is inside of it.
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

    /// Whether a value is `$this`, at least in one case.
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

    /// What a function returns, if every `return` says it without any detour.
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
        let mut parents = list(node.part(Kind::BaseClause));
        if kind != ClassKind::Interface {
            parents.truncate(1);
        }
        let mut interfaces = list(node.part(Kind::InterfaceClause));
        let parent = match parents.first() {
            Some(Ty::Class((parent, _))) if kind == ClassKind::Class => Some(*parent),
            _ => None,
        };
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
                interfaces,
                traits: Vec::new(),
                rules: Vec::new(),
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
                signature: Signature {
                    doc: member.ty,
                    ..Signature::default()
                },
            });
        }
        self.out.code.classes.push(class);
        self.out.class_places.push(places);
    }

    /// Adds what a comment says about the type parameters of a parent.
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
                if node.text(self.source).starts_with("/**") {
                    comment = Some(node.byte_range());
                }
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
            self.keep_comment(node, &comment.take());
            match node.k() {
                Kind::MethodDeclaration => {
                    let name = node.field("name").filter(|_| header.is_broken);
                    if let Some(name) = name
                        && node.part(Kind::VisibilityModifier).is_none()
                        && let Some(name) = context.imports.declared(name.text(self.source))
                    {
                        // It is a function if only the end of the class is missing.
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

    /// What is in front of the name of a member. A declaration can have many names, so this is read
    /// once for all of them.
    fn modifiers(&self, node: Node<'_>) -> (Visibility, bool) {
        let mut words = node.children();
        // `private(set)` is only about writing.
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
        let signature = self.signature(node, doc, &context);
        if name.text(self.source).eq_ignore_ascii_case("__construct") {
            let parameters = node.field("parameters").into_iter();
            let parameters = parameters.flat_map(|all| all.children()).filter(|node| {
                let name = parameter_name(*node).and_then(|name| variable(name, self.source));
                name.is_some()
            });
            for (node, parameter) in parameters.zip(&signature.parameters) {
                let name = parameter_name(node).filter(|_| node.k() == Kind::PropertyPromotion);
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
        let member = self.member(self.modifiers(node), Space::Method, name, signature);
        out(member.map(|(place, member)| {
            (
                place,
                Member {
                    is_abstract,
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
            let signature = Signature {
                native: native.clone(),
                doc: doc.map(|(_, ty)| ty.clone()),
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

/// The class of `new Name`.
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
