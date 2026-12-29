//! Goes through a file: what it declares, and which names its types, imports and headers have.
//! [`crate::code`] reads the code of values.

use std::rc::Rc;

use frigg_scip::{Budget, Key, Name, SymbolKind, View};
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Roc;
use crate::facts::{
    Annotation, Facts, HeaderKind, Ident, Item, Root, TypeCode, TypeItem, TypeKind, Value,
    WhereCode,
};
use crate::lower::{Lower, cuts, is_lambda, single_name, tag_name};
use crate::project::{Answer, Question, TypeAnswer, ValueAnswer};
use crate::solve::{Mark, Table};
use crate::syntax::{Kind, NodeExt, words};
use crate::types::{Definition, Id, PART, Required, Scheme, Scope, Ty, WhereSet};

/// Where something begins and ends in the text.
pub(crate) type At = (u32, u32);

/// What there is to say about a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mention {
    Refer(Id),
    Outside,
    Open,
}

pub(crate) fn local_mention(id: Option<u32>) -> Mention {
    id.map_or(Mention::Open, |id| Mention::Refer(Id::Local(id)))
}

/// A place where something is declared.
#[derive(Debug)]
pub(crate) struct Defined {
    pub at: At,
    pub id: Id,
    pub kind: SymbolKind,
    pub ty: Option<Ty>,
}

/// What the name of a type means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Named {
    Key {
        key: Key,
        is_builtin: bool,
        is_alias: bool,
    },
    /// Declared in a function, with the number of its symbol.
    Local(u32),
    /// `Thing : thing`, with the number of the variable and that of the symbol.
    Rigid {
        number: u32,
        symbol: u32,
    },
    Outside,
    Unknown,
}

/// A type that is declared in a function.
#[derive(Debug)]
pub(crate) struct LocalType {
    pub definition: Definition,
    /// Without a number if there are more with the name.
    pub members: FxHashMap<Name, (Option<u32>, Scheme)>,
}

/// A variable of an annotation in the code that it belongs to.
#[derive(Debug, Default)]
pub(crate) struct Rigid {
    /// The number of its symbol.
    symbol: u32,
    pub methods: Vec<Required>,
}

/// A name that is declared in a function.
#[derive(Debug, Clone)]
pub(crate) struct Local {
    /// `None` if nobody knows what it is, because the code there cannot be read.
    pub id: Option<u32>,
    /// Where it is declared.
    pub at: u32,
    pub scheme: Rc<Scheme>,
    /// How many functions are around the declaration.
    pub functions: u32,
    /// The pattern that it is in.
    pub pattern: u32,
}

/// What is in scope at some place in the code.
#[derive(Debug, Default)]
pub(crate) struct Place {
    /// The types whose `.{ }` are around it.
    around: Rc<[Key]>,
    pub names: FxHashMap<Name, Vec<Local>>,
    types: FxHashMap<Name, Vec<Named>>,
    /// Variables of annotations by their numbers.
    variables: FxHashMap<Name, Vec<u32>>,
    undo: Vec<(Space, Name)>,
    /// What the functions around it return.
    pub returns: Vec<Ty>,
    /// What does not see itself, but something else with its name.
    besides: Option<Key>,
}

#[derive(Debug, Clone, Copy)]
enum Space {
    Value,
    Type,
    Variable,
}

/// How far the code of a declaration was read.
#[derive(Debug, Clone)]
enum State {
    Waiting,
    Reading(Ty),
    Read(Scheme),
}

/// A value at the top of the file or in a type.
#[derive(Debug, Clone)]
struct Own<'t> {
    annotation: Option<Node<'t>>,
    value: Option<Node<'t>>,
    around: Rc<[Key]>,
    state: State,
}

/// A part of the file at the top or in a type.
struct Step<'t> {
    node: Node<'t>,
    around: Rc<[Key]>,
}

pub(crate) struct Reader<'v, 'p, 't> {
    pub view: &'v View<'p, Roc>,
    pub budget: &'v Budget,
    pub file: Name,
    /// The name of the type that other files can import, and so get values of the types in it.
    pub module: Option<Name>,
    pub text: &'t str,
    is_app: bool,
    /// The types that the platform does not know, by the names that it has for them.
    required: FxHashMap<Name, Ty>,
    pub table: Table,
    pub place: Place,
    pub said: Vec<(At, Mention)>,
    pub defined: Vec<Defined>,
    /// Methods of values about whose type nothing is known, by their sites.
    pub unclear: Vec<u32>,
    /// Code that is nested too deep.
    pub cut: Vec<At>,
    /// From which place on names mean nothing that is declared before another place.
    broken: Vec<(u32, u32)>,
    /// What is declared where a name begins.
    pub idents: FxHashMap<u32, Id>,
    pub local_types: FxHashMap<u32, LocalType>,
    pub rigids: Vec<Rigid>,
    own: FxHashMap<Key, Own<'t>>,
    symbols: u32,
    pub patterns: u32,
    /// What `|>` and `->` put in front of the arguments of a call, by the node of the call.
    pub piped: FxHashMap<usize, Ty>,
    pub sent: FxHashMap<usize, Ty>,
}

pub(crate) fn at(node: Node<'_>) -> At {
    (node.start_byte() as u32, node.end_byte() as u32)
}

impl<'v, 'p, 't> Reader<'v, 'p, 't> {
    pub(crate) fn new(view: &'v View<'p, Roc>, file: Name, text: &'t str) -> Self {
        Self {
            view,
            budget: view.budget(),
            file,
            module: None,
            text,
            is_app: false,
            required: FxHashMap::default(),
            table: Table::default(),
            place: Place::default(),
            said: Vec::new(),
            defined: Vec::new(),
            unclear: Vec::new(),
            cut: Vec::new(),
            broken: Vec::new(),
            idents: FxHashMap::default(),
            local_types: FxHashMap::default(),
            rigids: Vec::new(),
            own: FxHashMap::default(),
            symbols: 0,
            patterns: 0,
            piped: FxHashMap::default(),
            sent: FxHashMap::default(),
        }
    }

    /// Whether a type comes with Roc.
    pub(crate) fn is_builtin(&self, key: Key) -> bool {
        self.definition(Id::Key(key))
            .is_none_or(|definition| definition.is_builtin)
    }

    pub(crate) fn symbol(&mut self) -> u32 {
        self.symbols += 1;
        self.symbols - 1
    }

    pub(crate) fn say(&mut self, at: At, mention: Mention) {
        let mention = match mention {
            Mention::Refer(Id::Outside) => Mention::Outside,
            mention => mention,
        };
        self.said.push((at, mention));
    }

    pub(crate) fn name(&self, node: Node<'_>) -> Name {
        let text = node.text(self.text);
        let _ = self.budget.spend(1 + text.len() / 16);
        Name::of(text)
    }

    /// The words in a node with their places.
    pub(crate) fn words(&self, node: Node<'_>) -> Vec<(Name, At)> {
        let text = node.text(self.text);
        if !self.budget.spend(1 + text.len() / 8) {
            return Vec::new();
        }
        let start = node.start_byte();
        let words = words(text).map(|(at, word)| {
            let at = start + at;
            (Name::of(word), (at as u32, (at + word.len()) as u32))
        });
        words.collect()
    }

    /// The names in `Type.name`. What comes after an error is not a part of it: in `Type., name` the
    /// name stands for itself.
    pub(crate) fn path(&self, node: Node<'_>) -> Vec<(Name, At)> {
        let mut words = self.words(node);
        if node.has_error()
            && let Some(error) = node.children().find(|part| part.is_error())
        {
            words.retain(|(_, at)| at.0 < error.start_byte() as u32);
        }
        words
    }

    /// Reads the whole file.
    pub(crate) fn read(&mut self, root: Node<'t>, facts: &Facts) {
        let header = facts.header.as_ref();
        self.is_app = header.is_some_and(|header| header.kind == HeaderKind::App);
        for package in header.iter().flat_map(|header| &header.packages) {
            self.define(&package.name, SymbolKind::Package);
        }
        self.define_items(&facts.items, false);
        self.broken = cuts(root, self.budget);
        let mut steps = Vec::new();
        self.collect(root, [].into(), &mut steps);
        let mut imports = 0;
        for Step { node, around } in steps {
            if !self.budget.spend(1) {
                break;
            }
            self.place.around = around;
            match node.k() {
                Kind::AppHeader | Kind::PackageHeader | Kind::PlatformHeader => self.header(node),
                Kind::Import => {
                    // An import that cannot be read has no number.
                    if let Some(import) = Lower::new(self.text, self.budget).import(node) {
                        self.import(node, imports, &import.root);
                        imports += 1;
                    }
                }
                Kind::ImportFile => {
                    let ty = node.part(Kind::ConcreteType);
                    self.type_names(ty);
                }
                Kind::Annotation | Kind::DerivedMethod | Kind::Value | Kind::Var => {
                    self.top_value(node);
                }
                Kind::Alias | Kind::Nominal | Kind::Opaque => {
                    let name = node.part(Kind::ApplyType);
                    let name = name.and_then(|head| head.part(Kind::ConcreteType));
                    let id = name.and_then(|name| self.idents.get(&at(name).0)).copied();
                    // A type sees what is in it, and another name for a type does not see itself.
                    if let Some(Id::Key(key)) = id {
                        if node.k() == Kind::Alias {
                            self.place.besides = Some(key);
                        } else if self.budget.spend(self.place.around.len()) {
                            let around = self.place.around.iter().copied();
                            self.place.around = around.chain([key]).collect();
                        }
                    }
                    self.scoped(|reader| reader.type_head(node));
                    self.place.besides = None;
                }
                Kind::WhereAlias => self.scoped(|reader| reader.where_alias(node)),
                _ => self.alone(node),
            }
        }
    }

    /// Everything at the top of the file and in its types, in the order of the text.
    fn collect(&mut self, around: Node<'t>, keys: Rc<[Key]>, steps: &mut Vec<Step<'t>>) {
        // The annotation of the value that follows.
        let mut before: Option<(Name, Node<'t>)> = None;
        for node in around.parts() {
            if !self.budget.spend(1) {
                return;
            }
            let annotated = before.take();
            steps.push(Step {
                node,
                around: keys.clone(),
            });
            match node.k() {
                Kind::Annotation | Kind::DerivedMethod => {
                    let name = node.part(Kind::AnnotatedName);
                    let Some(name) = name.and_then(|name| name.part(Kind::Identifier)) else {
                        continue;
                    };
                    before = Some((self.name(name), node));
                    if let Some(Id::Key(key)) = self.idents.get(&at(name).0) {
                        self.own.insert(
                            *key,
                            Own {
                                annotation: Some(node),
                                value: None,
                                around: keys.clone(),
                                state: State::Waiting,
                            },
                        );
                    }
                }
                Kind::Value => {
                    let Some(name) = single_name(node) else {
                        continue;
                    };
                    let Some(Id::Key(key)) = self.idents.get(&at(name).0).copied() else {
                        continue;
                    };
                    let word = self.name(name);
                    let annotation = annotated.filter(|(name, _)| *name == word);
                    if let Some((_, annotation)) = annotation
                        && let Some(name) = annotation.part(Kind::AnnotatedName)
                    {
                        self.say(at(name), Mention::Refer(Id::Key(key)));
                    }
                    self.own.insert(
                        key,
                        Own {
                            annotation: annotation.map(|(_, node)| node),
                            value: Some(node),
                            around: keys.clone(),
                            state: State::Waiting,
                        },
                    );
                }
                Kind::Alias | Kind::Nominal | Kind::Opaque => {
                    let name = node.part(Kind::ApplyType);
                    let name = name.and_then(|head| head.part(Kind::ConcreteType));
                    let id = name.and_then(|name| self.idents.get(&at(name).0)).copied();
                    let Some(members) = node.part(Kind::Members) else {
                        continue;
                    };
                    let Some(Id::Key(key)) = id.filter(|_| self.budget.spend(keys.len())) else {
                        self.cut.push(at(members));
                        continue;
                    };
                    let inner = keys.iter().copied().chain([key]).collect();
                    let budget = self.budget;
                    let read = budget.deeper(|| self.collect(members, inner, steps));
                    if read.is_none() {
                        self.cut.push(at(members));
                    }
                }
                _ => {}
            }
        }
    }

    // ---- what the file declares ----

    pub(crate) fn define(&mut self, ident: &Ident, kind: SymbolKind) {
        let id = match ident.mark.key {
            Some(key) => Id::Key(key),
            None => Id::Local(self.symbol()),
        };
        self.define_at((ident.mark.start, ident.mark.end), id, kind, None);
    }

    pub(crate) fn define_at(&mut self, at: At, id: Id, kind: SymbolKind, ty: Option<Ty>) {
        self.idents.insert(at.0, id);
        self.defined.push(Defined { at, id, kind, ty });
    }

    fn define_items(&mut self, items: &[Item], is_member: bool) {
        for item in items {
            if !self.budget.spend(1) {
                return;
            }
            match item {
                Item::Value(value) => {
                    self.define(&value.name, value_kind(value, is_member));
                    if let Some(annotation) = &value.annotation {
                        self.define_annotation(annotation);
                    }
                }
                Item::Type(ty) => self.define_type(ty),
                Item::Where(alias) => {
                    self.define(&alias.name, SymbolKind::Trait);
                    self.define_required(&alias.wheres);
                }
            }
        }
    }

    fn define_type(&mut self, ty: &TypeItem) {
        let kind = match (ty.kind, &ty.backing) {
            (TypeKind::Alias, _) => SymbolKind::TypeAlias,
            (_, TypeCode::Tags { .. }) => SymbolKind::Enum,
            _ => SymbolKind::Struct,
        };
        self.define(&ty.name, kind);
        self.define_parts(&ty.backing);
        let budget = self.budget;
        budget.deeper(|| self.define_items(&ty.items, true));
    }

    pub(crate) fn define_annotation(&mut self, annotation: &Annotation) {
        self.define_parts(&annotation.ty);
        self.define_required(&annotation.wheres);
    }

    fn define_required(&mut self, wheres: &[WhereCode]) {
        for required in wheres {
            if let WhereCode::Method { name, ty, .. } = required {
                self.define(name, SymbolKind::Method);
                self.define_parts(ty);
            }
        }
    }

    /// Fields and tags of a type.
    pub(crate) fn define_parts(&mut self, code: &TypeCode) {
        let mut waiting = vec![code];
        while let Some(code) = waiting.pop() {
            if !self.budget.spend(1) {
                return;
            }
            match code {
                TypeCode::Any | TypeCode::Variable(_) => {}
                TypeCode::Named { arguments, .. } | TypeCode::Tuple(arguments) => {
                    waiting.extend(arguments);
                }
                TypeCode::Record { fields, .. } => {
                    for field in fields {
                        self.define(&field.name, SymbolKind::Field);
                        waiting.push(&field.ty);
                    }
                }
                TypeCode::Tags { tags, .. } => {
                    for tag in tags {
                        self.define(&tag.name, SymbolKind::EnumMember);
                        waiting.extend(&tag.values);
                    }
                }
                TypeCode::Function { parameters, result } => {
                    waiting.extend(parameters);
                    waiting.push(result);
                }
            }
        }
    }

    // ---- scopes ----

    /// Reads something whose names are not visible after it.
    pub(crate) fn scoped<T>(&mut self, inner: impl FnOnce(&mut Self) -> T) -> T {
        let mark = self.place.undo.len();
        let result = inner(self);
        while self.place.undo.len() > mark {
            let Some((space, name)) = self.place.undo.pop() else {
                break;
            };
            match space {
                Space::Value => drop(self.place.names.get_mut(&name).and_then(Vec::pop)),
                Space::Type => drop(self.place.types.get_mut(&name).and_then(Vec::pop)),
                Space::Variable => drop(self.place.variables.get_mut(&name).and_then(Vec::pop)),
            }
        }
        result
    }

    pub(crate) fn add_name(&mut self, name: Name, local: Local) {
        self.place.names.entry(name).or_default().push(local);
        self.place.undo.push((Space::Value, name));
    }

    pub(crate) fn add_type(&mut self, name: Name, ty: Named) {
        self.place.types.entry(name).or_default().push(ty);
        self.place.undo.push((Space::Type, name));
    }

    pub(crate) fn variable(&self, name: Name) -> Option<u32> {
        self.place.variables.get(&name)?.last().copied()
    }

    /// A variable in a type. The first place where it is written declares it.
    fn type_variable(&mut self, node: Node<'_>) {
        if node.text(self.text).starts_with('_') {
            return self.say(at(node), Mention::Outside);
        }
        let name = self.name(node);
        if let Some(number) = self.variable(name) {
            if self.broken_before(at(node)) > 0 {
                return self.say(at(node), Mention::Open);
            }
            let symbol = self.rigids[number as usize].symbol;
            return self.say(at(node), Mention::Refer(Id::Local(symbol)));
        }
        let symbol = self.symbol();
        self.define_at(at(node), Id::Local(symbol), SymbolKind::TypeParameter, None);
        let number = self.rigids.len() as u32;
        self.rigids.push(Rigid {
            symbol,
            methods: Vec::new(),
        });
        self.place.variables.entry(name).or_default().push(number);
        self.place.undo.push((Space::Variable, name));
    }

    /// The type as the code sees it that its annotation belongs to.
    pub(crate) fn fixed(&mut self, ty: &Ty) -> Ty {
        let (budget, table) = (self.budget, &mut self.table);
        let variables = &self.place.variables;
        ty.map(budget, &mut |ty| match ty {
            Ty::Variable(name) => {
                let known = variables.get(name).and_then(|all| all.last());
                Some(match known {
                    Some(number) => Ty::Rigid(*number),
                    None => {
                        let _ = budget.spend(PART);
                        table.fresh()
                    }
                })
            }
            _ => None,
        })
    }

    /// The type with the variables from outside of a declaration that has these parameters.
    pub(crate) fn outer(&self, ty: &Ty, parameters: &[Name]) -> Ty {
        let parameters: FxHashSet<_> = parameters.iter().collect();
        ty.map(self.budget, &mut |ty| match ty {
            Ty::Variable(name) if !parameters.contains(name) => self.variable(*name).map(Ty::Rigid),
            _ => None,
        })
    }

    // ---- types ----

    fn found(answer: Option<Answer<'p>>) -> Named {
        match answer {
            Some(Answer::Type(TypeAnswer::Declared {
                key,
                is_builtin,
                is_alias,
            })) => Named::Key {
                key,
                is_builtin,
                is_alias,
            },
            Some(Answer::Type(TypeAnswer::Outside)) => Named::Outside,
            _ => Named::Unknown,
        }
    }

    /// Asks from the inside to the outside, and leaves out what does not see itself.
    fn ask_around(
        &self,
        make: impl Fn(Option<Key>) -> Question,
        key_of: impl Fn(&Answer<'p>) -> Option<Key>,
    ) -> Option<Answer<'p>> {
        let around = &self.place.around;
        let answer = self.view.ask(make(around.last().copied()))?;
        if self.place.besides.is_none() || key_of(&answer) != self.place.besides {
            return Some(answer);
        }
        let next = around.len().checked_sub(1)?;
        let next = next.checked_sub(1).map(|next| around[next]);
        let answer = self.view.ask(make(next))?;
        (key_of(&answer) != self.place.besides).then_some(answer)
    }

    pub(crate) fn find_type(&self, name: Name) -> Named {
        if let Some(found) = self.place.types.get(&name).and_then(|all| all.last()) {
            return *found;
        }
        let file = self.file;
        let answer = self.ask_around(
            |around| Question::Type { file, around, name },
            |answer| match answer {
                Answer::Type(TypeAnswer::Declared { key, .. }) => Some(*key),
                _ => None,
            },
        );
        // `Str : Str`, which the whole file sees if it is in the type of the module.
        let is_itself = answer.is_none() && self.place.besides.is_some();
        let builtin = || self.view.ask(Question::Builtin(name));
        Self::found(answer.or_else(|| is_itself.then(builtin)?))
    }

    /// A type that every file sees.
    pub(crate) fn builtin(&self, name: &str, arguments: Vec<Ty>) -> Ty {
        let named = Self::found(self.view.ask(Question::Builtin(Name::of(name))));
        self.type_of(named, arguments)
    }

    fn inner_type(&self, around: Named, name: Name) -> Named {
        match around {
            Named::Key { key, .. } => {
                Self::found(self.view.ask(Question::InnerType { of: key, name }))
            }
            Named::Outside => Named::Outside,
            Named::Local(_) | Named::Rigid { .. } | Named::Unknown => Named::Unknown,
        }
    }

    /// The first type of a path in a type. The name of the module means the module there, whatever
    /// else is called like it.
    fn first_type(&self, name: Name, is_alone: bool) -> Named {
        if is_alone || self.module != Some(name) {
            return self.find_type(name);
        }
        Self::found(self.view.ask(Question::Type {
            file: self.file,
            around: None,
            name,
        }))
    }

    /// The type that the words of a path mean, and what each of them means. Code can have the path
    /// in front of something else.
    pub(crate) fn type_path(&mut self, path: &[(Name, At)], is_code: bool) -> Named {
        let mut found = Named::Unknown;
        for (position, (name, at)) in path.iter().enumerate() {
            found = match position {
                0 => self.first_type(*name, is_code || path.len() == 1),
                _ => self.inner_type(found, *name),
            };
            match found {
                Named::Key {
                    is_builtin: true, ..
                }
                | Named::Outside => self.say(*at, Mention::Outside),
                Named::Key { key, .. } => self.say(*at, Mention::Refer(Id::Key(key))),
                Named::Local(symbol) | Named::Rigid { symbol, .. } => {
                    self.say(*at, Mention::Refer(Id::Local(symbol)));
                }
                Named::Unknown => {}
            }
        }
        found
    }

    pub(crate) fn type_of(&self, named: Named, mut arguments: Vec<Ty>) -> Ty {
        let (id, is_alias) = match named {
            Named::Outside => return Ty::Outside,
            Named::Unknown => return Ty::Unknown,
            Named::Rigid { number, .. } => return Ty::Rigid(number),
            Named::Key { key, is_alias, .. } => (Id::Key(key), is_alias),
            Named::Local(number) => {
                let local = self.local_types.get(&number);
                let is_alias = local.is_none_or(|local| local.definition.kind == TypeKind::Alias);
                (Id::Local(number), is_alias)
            }
        };
        if is_alias {
            let definition = self.definition(id);
            return definition.map_or(Ty::Unknown, |definition| {
                definition.backing(&arguments, self.budget)
            });
        }
        if arguments.is_empty()
            && let Some(definition) = self.definition(id)
            && self.budget.spend(PART * definition.parameters.len())
        {
            arguments.resize(definition.parameters.len(), Ty::Unknown);
        }
        Ty::Named {
            id,
            arguments: arguments.into(),
        }
    }

    /// The type with any arguments, for a value that is made from it.
    pub(crate) fn any_of(&mut self, named: Named) -> Ty {
        let id = match named {
            Named::Key { key, .. } => Some(Id::Key(key)),
            Named::Local(number) => Some(Id::Local(number)),
            _ => None,
        };
        let definition = id.and_then(|id| self.definition(id));
        let count = definition.map_or(0, |definition| definition.parameters.len());
        let arguments = match self.budget.spend(PART * count) {
            true => (0..count).map(|_| self.fresh()).collect(),
            false => Vec::new(),
        };
        self.type_of(named, arguments)
    }

    /// Says what the names in a type mean.
    pub(crate) fn type_names(&mut self, node: Option<Node<'t>>) {
        let Some(node) = node else {
            return;
        };
        // Code in a type is read after it, when all variables are known.
        let mut code = Vec::new();
        let mut end = 0;
        for part in node.descendants() {
            if part.start_byte() < end {
                continue;
            }
            if !self.budget.spend(1) {
                return;
            }
            match part.k() {
                Kind::ConcreteType => {
                    end = part.end_byte();
                    let path = self.path(part);
                    let around = part.parent().and_then(|around| around.parent());
                    match around.is_some_and(|around| around.k() == Kind::WhereMethod)
                        && part
                            .parent()
                            .is_some_and(|around| around.k() == Kind::ApplyType)
                    {
                        true => self.where_path(&path),
                        false => drop(self.type_path(&path, false)),
                    }
                }
                Kind::TypeVariable => self.type_variable(part),
                Kind::Body => {
                    end = part.end_byte();
                    code.push(part);
                }
                _ => {}
            }
        }
        for body in code {
            let ty = body.parent().and_then(|field| {
                let ty = field.parts().find(|part| part.is_type())?;
                Some(Lower::new(self.text, self.budget).annotation(ty).ty)
            });
            let ty = ty.map_or(Ty::Unknown, |ty| self.ty(&ty));
            let mark = self.start();
            let ty = self.fixed(&ty);
            self.expression(body, &ty);
            self.finish(&ty, mark, false);
        }
    }

    /// `Module.Showable` in a `where`
    fn where_path(&mut self, path: &[(Name, At)]) {
        let Some(((_, at), types)) = path.split_last() else {
            return;
        };
        self.type_path(types, false);
        let names: Vec<_> = path.iter().map(|(name, _)| *name).collect();
        if let Some(set) = self.where_set(&names) {
            self.say(*at, Mention::Refer(Id::Key(set.key)));
        }
    }

    /// The declaration of a type, without its members.
    pub(crate) fn type_head(&mut self, node: Node<'t>) {
        let mut parts = node.parts().filter(|part| part.is_type());
        let head = parts.next();
        let parameters = head.into_iter().flat_map(|head| head.parts());
        for parameter in parameters.filter(|part| part.k() == Kind::TypeArgument) {
            if let Some(variable) = parameter.part(Kind::TypeVariable) {
                self.type_variable(variable);
            }
        }
        self.type_names(parts.next());
    }

    fn where_alias(&mut self, node: Node<'t>) {
        let variable = node.part(Kind::Variable);
        if let Some(variable) = variable.and_then(|variable| variable.part(Kind::Identifier)) {
            self.type_variable(variable);
        }
        let head = node.part(Kind::ApplyType);
        let parameters = head.into_iter().flat_map(|head| head.parts());
        for parameter in parameters.filter(|part| part.k() == Kind::TypeArgument) {
            if let Some(variable) = parameter.part(Kind::TypeVariable) {
                self.type_variable(variable);
            }
        }
        self.type_names(node.part(Kind::WhereList));
    }

    // ---- values ----

    /// The place in front of which nothing is declared that a name here could mean for certain.
    pub(crate) fn broken_before(&self, at: At) -> u32 {
        let next = self.broken.partition_point(|(from, _)| *from <= at.0);
        let last = next.checked_sub(1).map(|last| self.broken[last]);
        last.map_or(0, |(_, before)| before)
    }

    /// Starts to read something that others can use with its own types. [`Self::finish`] ends it.
    pub(crate) fn start(&mut self) -> Mark {
        self.table.level += 1;
        self.table.mark()
    }

    fn top_value(&mut self, node: Node<'t>) {
        let name = match node.k() {
            Kind::Value => single_name(node),
            Kind::Var => node.part(Kind::Identifier),
            _ => {
                let name = node.part(Kind::AnnotatedName);
                name.and_then(|name| name.part(Kind::Identifier))
            }
        };
        let id = name.and_then(|name| self.idents.get(&at(name).0)).copied();
        match id {
            Some(Id::Key(key)) if self.own.contains_key(&key) => drop(self.own_scheme(key)),
            // The value that follows an annotation reads it.
            _ if matches!(node.k(), Kind::Annotation | Kind::DerivedMethod) => {}
            _ => self.alone(node),
        }
    }

    /// Reads code that nothing else refers to.
    fn alone(&mut self, node: Node<'t>) {
        let mark = self.start();
        self.scoped(|reader| reader.statement(node));
        self.finish(&Ty::Unknown, mark, false);
    }

    /// The type of a value of this file, whose code is read if that has not happened yet.
    fn own_scheme(&mut self, key: Key) -> Option<Scheme> {
        let own = self.own.get(&key)?.clone();
        match own.state {
            State::Read(scheme) => return Some(scheme),
            State::Reading(ty) => {
                return Some(Scheme::of(ty));
            }
            State::Waiting => {}
        }
        let budget = self.budget;
        budget.deeper(|| self.read_own(key, &own))
    }

    fn read_own(&mut self, key: Key, own: &Own<'t>) -> Scheme {
        let mark = self.start();
        let is_function = own.value.is_some_and(is_lambda);
        let place = Place {
            around: own.around.clone(),
            besides: (!is_function).then_some(key),
            ..Place::default()
        };
        let place = std::mem::replace(&mut self.place, place);
        let (ty, scheme) = match own.annotation {
            Some(node) => self.annotation(node),
            None => (self.fresh(), None),
        };
        let state = match &scheme {
            Some(scheme) => State::Read(scheme.clone()),
            None => State::Reading(ty.clone()),
        };
        self.set_state(key, state);
        let required = self.required(own);
        if let (Some(required), false) = (&required, is_function) {
            self.unify(&ty, required);
        }
        if let Some(body) = own.value.and_then(|value| value.field("body")) {
            self.expression(body, &ty);
        }
        let is_shared = scheme.is_none() && self.module.is_some() && !own.around.is_empty();
        let (scheme, is_open) = self.finish_value(&ty, mark, scheme);
        self.place = place;
        if is_shared {
            self.share(&scheme);
        }
        // A function can have other types elsewhere.
        if let (Some(required), true) = (&required, is_function) {
            let used = self.instance(&scheme);
            self.unify(&used, required);
        }
        self.set_scheme(key, scheme.clone());
        if is_open {
            self.table.values.push((key, is_shared));
        }
        scheme
    }

    /// The type of a value whose code was read.
    pub(crate) fn read_scheme(&self, key: Key) -> Option<Scheme> {
        match &self.own.get(&key)?.state {
            State::Read(scheme) => Some(scheme.clone()),
            _ => None,
        }
    }

    pub(crate) fn set_scheme(&mut self, key: Key, scheme: Scheme) {
        self.set_state(key, State::Read(scheme));
    }

    /// The type that the platform requires for a value of an app.
    fn required(&mut self, own: &Own<'t>) -> Option<Ty> {
        if !self.is_app || !own.around.is_empty() {
            return None;
        }
        let name = self.name(single_name(own.value?)?);
        let file = self.file;
        let Some(Answer::Required(ty)) = self.view.ask(Question::Required { file, name }) else {
            return None;
        };
        let (table, types) = (&mut self.table, &mut self.required);
        Some(ty.map(self.budget, &mut |ty| match ty {
            Ty::Variable(name) => {
                let ty = types.entry(*name).or_insert_with(|| table.fresh_outside());
                Some(ty.clone())
            }
            _ => None,
        }))
    }

    fn set_state(&mut self, key: Key, state: State) {
        if let Some(own) = self.own.get_mut(&key) {
            own.state = state;
        }
    }

    /// Notes the type of something that a pattern at the top of the file declares.
    pub(crate) fn set_own_type(&mut self, key: Key, ty: Ty) {
        self.own.insert(
            key,
            Own {
                annotation: None,
                value: None,
                around: [].into(),
                state: State::Read(Scheme::of(ty)),
            },
        );
    }

    /// The type that an annotation gives the code of a value, and the one that others see. There is
    /// none if the compiler derives it.
    pub(crate) fn annotation(&mut self, node: Node<'t>) -> (Ty, Option<Scheme>) {
        let ty = node.parts().find(|part| part.is_type());
        let annotation = Lower::new(self.text, self.budget).annotation_of(node);
        let Some(annotation) = annotation else {
            return (self.fresh(), None);
        };
        // The fields and tags at the top of the file are known already.
        let is_known = self.is_defined(&annotation);
        if !is_known {
            self.define_annotation(&annotation);
        }
        // Variables that are declared further outside stay what they are.
        let first = self.rigids.len() as u32;
        self.type_names(ty);
        let scheme = self.scheme(&annotation);
        let outer = scheme.ty.map(self.budget, &mut |ty| match ty {
            Ty::Variable(name) => {
                let number = self.variable(*name)?;
                (number < first).then_some(Ty::Rigid(number))
            }
            _ => None,
        });
        for required in scheme.required.iter() {
            let number = self.variable(required.variable);
            let Some(number) = number.filter(|_| self.budget.spend(PART)) else {
                continue;
            };
            let required = Required {
                ty: self.fixed(&required.ty),
                ..required.clone()
            };
            self.rigids[number as usize].methods.push(required);
        }
        let ty = self.fixed(&scheme.ty);
        if annotation.ty == TypeCode::Any {
            return (self.fresh(), None);
        }
        let scheme = Scheme {
            ty: outer,
            required: scheme.required,
        };
        (ty, Some(scheme))
    }

    fn is_defined(&self, annotation: &Annotation) -> bool {
        fn first(code: &TypeCode) -> Option<&Ident> {
            match code {
                TypeCode::Record { fields, .. } => fields.first().map(|field| &field.name),
                TypeCode::Tags { tags, .. } => tags.first().map(|tag| &tag.name),
                TypeCode::Named { arguments, .. } | TypeCode::Tuple(arguments) => {
                    arguments.iter().find_map(first)
                }
                TypeCode::Function { parameters, result } => {
                    parameters.iter().find_map(first).or_else(|| first(result))
                }
                _ => None,
            }
        }
        let required = annotation
            .wheres
            .iter()
            .find_map(|required| match required {
                WhereCode::Method { name, .. } => Some(name),
                WhereCode::Alias { .. } => None,
            });
        let ident = first(&annotation.ty).or(required);
        ident.is_none_or(|ident| self.idents.contains_key(&ident.mark.start))
    }

    /// What a value is called from the place where the code is.
    pub(crate) fn find_value(&mut self, name: Name, at: At) -> Option<Ty> {
        let answer = self.value_answer(name);
        self.answered_at(answer, at)
    }

    fn value_answer(&self, name: Name) -> Option<Answer<'p>> {
        let file = self.file;
        self.ask_around(
            |around| Question::Value { file, around, name },
            |answer| match answer {
                Answer::Value(ValueAnswer::Declared { key, .. }) => Some(*key),
                _ => None,
            },
        )
    }

    /// Says what the name of a value means, and returns the type of the value for this use of it.
    pub(crate) fn answered_at(&mut self, answer: Option<Answer<'p>>, at: At) -> Option<Ty> {
        let (mention, scheme) = self.answered(answer);
        self.said.extend(mention.map(|mention| (at, mention)));
        scheme.map(|scheme| self.instance(&scheme))
    }

    /// What the name of a value means, and the type of the value.
    pub(crate) fn answered(
        &mut self,
        answer: Option<Answer<'p>>,
    ) -> (Option<Mention>, Option<Scheme>) {
        let Some(Answer::Value(answer)) = answer else {
            return (None, None);
        };
        match answer {
            ValueAnswer::Outside => (Some(Mention::Outside), Some(Scheme::unknown())),
            ValueAnswer::Unknown => (Some(Mention::Open), None),
            ValueAnswer::Declared {
                key,
                is_builtin,
                scheme,
            } => {
                let scheme = scheme.or_else(|| self.own_scheme(key));
                let mention = match is_builtin {
                    true => Mention::Outside,
                    false => Mention::Refer(Id::Key(key)),
                };
                (Some(mention), Some(scheme.unwrap_or_else(Scheme::unknown)))
            }
        }
    }

    // ---- headers and imports ----

    fn header(&mut self, node: Node<'t>) {
        let kind = node.k();
        let mut end = 0;
        for part in node.descendants() {
            if part.start_byte() < end {
                continue;
            }
            if !self.budget.spend(1) {
                return;
            }
            match part.k() {
                Kind::TypedName | Kind::RequiresFor => {
                    end = part.end_byte();
                    self.scoped(|reader| {
                        for variable in part.parts() {
                            if variable.k() == Kind::TypeVariable && part.k() == Kind::RequiresFor {
                                reader.type_variable(variable);
                            }
                        }
                        reader.type_names(part.parts().filter(|part| part.is_type()).last());
                    });
                }
                // Names of files and systems.
                Kind::Targets => {
                    end = part.end_byte();
                }
                Kind::ProvidedNames | Kind::PlatformExposed if kind != Kind::AppHeader => {
                    end = part.end_byte();
                    for (name, at) in self.words(part) {
                        let question = Question::Exposed {
                            file: self.file,
                            name,
                        };
                        match Self::found(self.view.ask(question)) {
                            Named::Key { key, .. } => self.say(at, Mention::Refer(Id::Key(key))),
                            Named::Outside => self.say(at, Mention::Outside),
                            _ => self.say(at, Mention::Open),
                        }
                    }
                }
                Kind::ProvidedNames => {
                    end = part.end_byte();
                    for (name, at) in self.words(part) {
                        let word = self.text.get(at.0 as usize..at.1 as usize);
                        match word.is_some_and(|word| word.starts_with(char::is_uppercase)) {
                            true => drop(self.type_path(&[(name, at)], false)),
                            // The type that the platform requires says how it is used.
                            false => {
                                let answer = self.value_answer(name);
                                let (mention, _) = self.answered(answer);
                                self.said.extend(mention.map(|mention| (at, mention)));
                            }
                        }
                    }
                }
                Kind::Variable => {
                    end = part.end_byte();
                    self.path_value(part);
                }
                _ => {}
            }
        }
    }

    fn import(&mut self, node: Node<'t>, number: u32, root: &Root) {
        let question = Question::Import {
            file: self.file,
            number,
        };
        let Some(Answer::Import(answer)) = self.view.ask(question) else {
            return;
        };
        let path = node.parts().find(|part| {
            let kind = part.k();
            matches!(kind, Kind::ImportName | Kind::ImportPath)
        });
        let Some(path) = path else {
            return;
        };
        let words = self.path(path);
        let mut types = answer.types.iter().rev();
        let last = types.clone().next().copied();
        // The path ends with the module and the types in it.
        for (position, (_, at)) in words.iter().enumerate().rev() {
            let ty = types.next().copied();
            match (ty, position, root) {
                (Some(ty), ..) => self.say_type(ty, *at),
                (None, 0, Root::Shorthand(_)) => match answer.shorthand {
                    Some(key) => self.say(*at, Mention::Refer(Id::Key(key))),
                    None => self.say(*at, Mention::Open),
                },
                // A directory.
                _ => self.say(*at, Mention::Outside),
            }
        }
        let alias = node.parts().find(|part| part.k() == Kind::Module);
        if let (Some(alias), Some(last)) = (alias, last) {
            self.say_type(last, at(alias));
        }
        let Some(exposing) = node.part(Kind::Exposing) else {
            return;
        };
        for name in exposing.parts() {
            if !self.budget.spend(1) {
                return;
            }
            let (word, at) = (self.name(name), at(name));
            let is_type = name.part(Kind::Module).is_some();
            let question = match (last, is_type) {
                (Some(TypeAnswer::Declared { key, .. }), true) => Question::InnerType {
                    of: key,
                    name: word,
                },
                (Some(TypeAnswer::Declared { key, .. }), false) => Question::Member {
                    of: key,
                    name: word,
                },
                (Some(TypeAnswer::Outside), _) => {
                    self.say(at, Mention::Outside);
                    continue;
                }
                _ => {
                    self.say(at, Mention::Open);
                    continue;
                }
            };
            match self.view.ask(question) {
                Some(Answer::Type(ty)) => self.say_type(ty, at),
                Some(Answer::Value(ValueAnswer::Declared {
                    key,
                    is_builtin: false,
                    ..
                })) => self.say(at, Mention::Refer(Id::Key(key))),
                Some(Answer::Value(ValueAnswer::Unknown)) | None => self.say(at, Mention::Open),
                _ => self.say(at, Mention::Outside),
            }
        }
    }

    fn say_type(&mut self, ty: TypeAnswer, at: At) {
        self.say(
            at,
            match ty {
                TypeAnswer::Declared {
                    key,
                    is_builtin: false,
                    ..
                } => Mention::Refer(Id::Key(key)),
                TypeAnswer::Declared { .. } | TypeAnswer::Outside => Mention::Outside,
                TypeAnswer::Unknown => Mention::Open,
            },
        );
    }
}

impl Scope for Reader<'_, '_, '_> {
    fn budget(&self) -> &Budget {
        self.budget
    }

    fn id(&self, ident: &Ident) -> Option<Id> {
        self.idents.get(&ident.mark.start).copied()
    }

    fn named(&self, path: &[Name], arguments: Vec<Ty>) -> Ty {
        let Some((first, others)) = path.split_first() else {
            return Ty::Unknown;
        };
        let mut found = self.first_type(*first, others.is_empty());
        for name in others {
            found = self.inner_type(found, *name);
        }
        self.type_of(found, arguments)
    }

    fn where_set(&self, path: &[Name]) -> Option<WhereSet> {
        let question = Question::Where {
            file: self.file,
            around: self.place.around.last().copied(),
            path: path.into(),
        };
        match self.view.ask(question)? {
            Answer::Where(set) => Some(set),
            _ => None,
        }
    }
}

fn value_kind(value: &Value, is_member: bool) -> SymbolKind {
    let parameters = value
        .annotation
        .as_ref()
        .map(|annotation| &annotation.ty)
        .and_then(|ty| match ty {
            TypeCode::Function { parameters, .. } => Some(parameters.len()),
            _ => None,
        });
    match (is_member, value.is_function, parameters) {
        (_, false, _) => SymbolKind::Constant,
        (false, true, _) => SymbolKind::Function,
        (true, true, Some(0)) => SymbolKind::StaticMethod,
        (true, true, _) => SymbolKind::Method,
    }
}

/// Where the name of a tag in a type is.
pub(crate) fn tag_at(node: Node<'_>, text: &str) -> At {
    let range = tag_name(node, text);
    (range.start as u32, range.end as u32)
}
