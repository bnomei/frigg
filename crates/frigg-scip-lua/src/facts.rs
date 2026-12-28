//! What one file says, without where it says so.
//!
//! [`crate::lower`] writes this down once for every version of a file, and [`crate::project`] finds
//! out from the facts of all files what the names mean. All numbers count within a file, and most
//! of them refer to something that was written down before. [`Facts::is_sound`] checks this for facts
//! from an earlier run.

use frigg_scip::stored;

/// No name, no type and so on.
pub(crate) const NONE: u32 = u32::MAX;

pub(crate) type Name = u32;
pub(crate) type ExprId = u32;
pub(crate) type LocalId = u32;
pub(crate) type FunctionId = u32;
pub(crate) type TableId = u32;
pub(crate) type TypeId = u32;
pub(crate) type EntityId = u32;

/// The expressions that every file starts with.
pub(crate) const UNKNOWN: ExprId = 0;
pub(crate) const PLAIN: ExprId = 1;
/// The table of global variables, as the target of an assignment to one.
pub(crate) const GLOBALS: ExprId = 2;

/// The type of which nothing is known.
pub(crate) const ANY: TypeId = 0;

stored! {
    /// A part of one of the lists of a file.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub(crate) struct List {
        pub start: u32,
        pub length: u32,
    }

    /// What gives a value. Every place that names a global variable or a field has an expression of its
    /// own.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Expr {
        Unknown,
        /// `nil`, a number, a boolean: something without fields.
        Plain,
        Globals,
        /// A string, with its text if the code writes it down.
        Text(Name),
        /// A computed string that ends with this text.
        Ending(Name),
        Local(LocalId),
        Global(Name),
        Table(TableId),
        Function(FunctionId),
        Field { base: ExprId, name: Name },
        /// `table[index]` with an index that is not a name.
        Element(ExprId),
        Call(Call),
        /// A result of a call after the first one.
        Result { call: ExprId, position: u32 },
        /// What a variable of a `for` gets from the iterator.
        Step { iterator: ExprId, position: u32 },
        /// `one or other`.
        Either { one: ExprId, other: ExprId },
        /// A value of this type.
        Typed(TypeId),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Call {
        pub callee: ExprId,
        /// In [`Facts::values`].
        pub arguments: List,
        /// Whether the table of the callee is the first argument.
        pub is_method: bool,
        /// Whether it stands outside of all functions.
        pub is_top_level: bool,
        /// The name of what gets the result.
        pub entity: EntityId,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum LocalKind {
        Variable,
        Parameter,
        /// `self` in a function that is declared with `:`.
        Receiver,
        /// A variable of a `for`.
        Step,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Local {
        pub name: Name,
        pub kind: LocalKind,
        /// What the code assigns, in [`Facts::values`].
        pub values: List,
        pub ty: TypeId,
        pub entity: EntityId,
        /// Whether other files can refer to it, because a table hands it on under its own name.
        pub is_shared: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Function {
        pub entity: EntityId,
        /// In order, in [`Facts::values`] as numbers of variables. The first one is `self` for a
        /// function that is declared with `:`.
        pub parameters: List,
        /// In [`Facts::returns`].
        pub returns: List,
        /// The table that gets the function as a field.
        pub owner: ExprId,
        /// Annotated results, in [`Facts::type_lists`]. Several functions can have the same part, as in
        /// `given or function() end`.
        pub types: List,
        /// Whether it has a parameter with the name `self`.
        pub takes_self: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Returned {
        pub position: u32,
        pub value: ExprId,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Table {
        pub entity: EntityId,
        /// Whether it stands outside of all functions.
        pub is_top_level: bool,
        pub is_empty: bool,
        /// The class of the annotation at the variable that gets the table.
        pub class: Name,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum SetKind {
        /// `function a.b()`.
        Function,
        /// `---@field b`.
        Annotated,
        /// A key in a table constructor.
        Key,
        /// The call at the end of a table constructor, which adds all of its results.
        Rest,
        /// `a.b = value`.
        Assigned,
        /// `a[b] = value`, where `b` can be any name.
        Computed,
        /// `global b` without a value.
        Declared,
    }

    /// A place that gives a field or a global variable a value.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Set {
        pub table: ExprId,
        /// [`NONE`] for elements without a name.
        pub name: Name,
        pub value: ExprId,
        pub kind: SetKind,
        pub ty: TypeId,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Type {
        Any,
        /// Something without fields.
        Plain,
        Text,
        /// A class or an alias, with arguments in [`Facts::type_lists`].
        Named { name: Name, arguments: List },
        /// A type parameter of the function.
        Parameter(Name),
        /// A list or a table with values of this type.
        Values(TypeId),
        /// One of several, in [`Facts::type_lists`].
        OneOf(List),
        /// A function with these results, in [`Facts::type_lists`].
        Function(List),
        /// `{ name: type }`, with a [`Set`] for every field.
        Shape,
        /// The class that the text of the argument names.
        Quoted(Name),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Class {
        pub name: Name,
        /// In [`Facts::type_lists`].
        pub parents: List,
        /// What the variable gets that the class belongs to, if it is a call.
        pub value: ExprId,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Alias {
        pub name: Name,
        pub ty: TypeId,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Module {
        pub name: Name,
        pub path: Name,
    }

    /// The part of a symbol that a function, a table or a variable adds.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Entity {
        /// Always a smaller number than its own. The first entity is the file.
        pub parent: EntityId,
        pub name: Name,
        /// How many others with the same parent, name and kind come before.
        pub position: u32,
        pub kind: EntityKind,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum EntityKind {
        Function,
        Table,
        Variable,
    }

    /// Everything that a file says. See the types of the parts.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Facts {
        pub(crate) names: Vec<Box<str>>,
        pub(crate) exprs: Vec<Expr>,
        pub(crate) values: Vec<ExprId>,
        pub(crate) locals: Vec<Local>,
        /// The first one is the file itself.
        pub(crate) functions: Vec<Function>,
        pub(crate) returns: Vec<Returned>,
        pub(crate) tables: Vec<Table>,
        pub(crate) sets: Vec<Set>,
        pub(crate) types: Vec<Type>,
        pub(crate) type_lists: Vec<u32>,
        pub(crate) classes: Vec<Class>,
        pub(crate) aliases: Vec<Alias>,
        pub(crate) entities: Vec<Entity>,
        /// Names whose meaning is open, whatever other files say.
        pub(crate) open: Vec<Name>,
        /// Directories that the file adds to the search path, such as `src` from `src/?.lua`.
        pub(crate) search: Vec<Name>,
        /// The names of modules in the manifest of a package, each with the path of its file.
        pub(crate) modules: Vec<Module>,
        /// The name in `---@meta name`, by which other files can load the file.
        pub(crate) meta: Name,
        /// Whether global variables go to a table of the module, after a call of `module`.
        pub(crate) is_old_module: bool,
        /// Whether something changes the environment, so that global variables can mean anything, and
        /// those that the file sets can be fields of any table.
        pub(crate) has_environment: bool,
        /// Whether something is left out because it is nested too deep.
        pub(crate) is_cut: bool,
    }
}

impl List {
    pub(crate) fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.start as usize + self.length as usize
    }
}

impl Facts {
    /// The facts of an empty file.
    pub(crate) fn nothing() -> Self {
        Self {
            exprs: vec![Expr::Unknown, Expr::Plain, Expr::Globals],
            types: vec![Type::Any],
            entities: vec![Entity {
                parent: 0,
                name: NONE,
                position: 0,
                kind: EntityKind::Function,
            }],
            functions: vec![Function {
                entity: 0,
                parameters: List::default(),
                returns: List::default(),
                owner: NONE,
                types: List::default(),
                takes_self: false,
            }],
            meta: NONE,
            ..Self::default()
        }
    }

    /// How much there is to look at. The bytes in which the facts are kept are at least twice as
    /// many.
    pub(crate) fn size(&self) -> usize {
        self.exprs.len() + 2 * self.sets.len() + 2 * self.locals.len() + self.functions.len()
    }

    /// Whether a variable is a function.
    pub(crate) fn is_function(&self, local: LocalId) -> bool {
        match self.values[self.locals[local as usize].values.range()] {
            [value] => matches!(self.exprs[value as usize], Expr::Function(_)),
            _ => false,
        }
    }

    pub(crate) fn text(&self, name: Name) -> &str {
        self.names.get(name as usize).map_or("", |name| name)
    }

    /// Whether every number leads to something that exists.
    pub(crate) fn is_sound(&self) -> bool {
        let is_in = |id: u32, length: usize| (id as usize) < length;
        let name = |id: Name| id == NONE || is_in(id, self.names.len());
        let real_name = |id: Name| is_in(id, self.names.len());
        let expr = |id: ExprId| is_in(id, self.exprs.len());
        let local = |id: LocalId| is_in(id, self.locals.len());
        let entity = |id: EntityId| is_in(id, self.entities.len());
        let ty = |id: TypeId| is_in(id, self.types.len());
        let some_type = |id: TypeId| id == NONE || ty(id);
        let list = |list: List, length: usize| {
            u64::from(list.start) + u64::from(list.length) <= length as u64
        };
        let values = |part: List| list(part, self.values.len());
        let types = |part: List| list(part, self.type_lists.len());
        // The same part of a list could be named again and again. What is written by a run names
        // every part once.
        let total = |parts: &mut dyn Iterator<Item = List>, length: usize| {
            parts.map(|part| u64::from(part.length)).sum::<u64>() <= length as u64
        };
        let calls = self.exprs.iter().filter_map(|expr| match expr {
            Expr::Call(call) => Some(call.arguments),
            _ => None,
        });
        let of_locals = self.locals.iter().map(|local| local.values);
        let of_functions = self.functions.iter().map(|function| function.parameters);
        let type_parts = self.types.iter().filter_map(|ty| match ty {
            Type::Named {
                name: _,
                arguments: list,
            }
            | Type::OneOf(list)
            | Type::Function(list) => Some(*list),
            _ => None,
        });
        let parents = self.classes.iter().map(|class| class.parents);
        self.exprs
            .starts_with(&[Expr::Unknown, Expr::Plain, Expr::Globals])
            && self.types.first() == Some(&Type::Any)
            && !self.functions.is_empty()
            && !self.entities.is_empty()
            && total(
                &mut calls.chain(of_locals).chain(of_functions),
                self.values.len(),
            )
            && total(
                &mut self.functions.iter().map(|function| function.returns),
                self.returns.len(),
            )
            && total(&mut type_parts.chain(parents), self.type_lists.len())
            && self.type_lists.iter().all(|id| ty(*id))
            && (0..).zip(&self.exprs).all(|(id, one)| match *one {
                Expr::Unknown | Expr::Plain | Expr::Globals => id < 3,
                Expr::Text(text) | Expr::Ending(text) => name(text),
                Expr::Local(id) => local(id),
                Expr::Global(text) => real_name(text),
                Expr::Table(id) => is_in(id, self.tables.len()),
                Expr::Function(id) => is_in(id, self.functions.len()),
                Expr::Field { base, name: text } => base < id && real_name(text),
                Expr::Element(base) => base < id,
                Expr::Call(call) => {
                    call.callee < id
                        && values(call.arguments)
                        && self.values[call.arguments.range()]
                            .iter()
                            .all(|id| expr(*id))
                        && (call.entity == NONE || entity(call.entity))
                }
                Expr::Result { call, .. } => {
                    call < id && matches!(self.exprs[call as usize], Expr::Call(_))
                }
                Expr::Step { iterator, .. } => iterator < id,
                Expr::Either { one, other } => one < id && other < id,
                Expr::Typed(id) => ty(id),
            })
            && self.locals.iter().all(|local| {
                real_name(local.name)
                    && values(local.values)
                    && self.values[local.values.range()].iter().all(|id| expr(*id))
                    && some_type(local.ty)
                    && entity(local.entity)
            })
            && self.functions.iter().all(|function| {
                entity(function.entity)
                    && values(function.parameters)
                    && self.values[function.parameters.range()]
                        .iter()
                        .all(|id| local(*id))
                    && list(function.returns, self.returns.len())
                    && (function.owner == NONE || expr(function.owner))
                    && types(function.types)
            })
            && self.returns.iter().all(|returned| expr(returned.value))
            && self
                .tables
                .iter()
                .all(|table| entity(table.entity) && name(table.class))
            && self.sets.iter().all(|set| {
                expr(set.table) && name(set.name) && expr(set.value) && some_type(set.ty)
            })
            && self.types.iter().all(|one| match *one {
                Type::Any | Type::Plain | Type::Text | Type::Shape => true,
                Type::Named {
                    name: text,
                    arguments,
                } => real_name(text) && types(arguments),
                Type::Values(id) => ty(id),
                Type::OneOf(parts) | Type::Function(parts) => types(parts),
                Type::Parameter(text) | Type::Quoted(text) => real_name(text),
            })
            && self.classes.iter().all(|class| {
                real_name(class.name)
                    && types(class.parents)
                    && (class.value == NONE || expr(class.value))
            })
            && self
                .aliases
                .iter()
                .all(|alias| real_name(alias.name) && ty(alias.ty))
            && (0..).zip(&self.entities).all(|(id, entity)| {
                (entity.parent < id || id == 0 && entity.parent == 0) && name(entity.name)
            })
            && self.open.iter().all(|id| real_name(*id))
            && self.search.iter().all(|id| real_name(*id))
            && self
                .modules
                .iter()
                .all(|module| real_name(module.name) && real_name(module.path))
            && name(self.meta)
    }
}
