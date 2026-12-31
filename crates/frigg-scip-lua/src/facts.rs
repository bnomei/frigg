//! Cached Lua expressions, assignments and annotation types without source positions.
//!
//! [`crate::lower`] produces file-local indices. [`Facts::is_sound`] checks cached
//! references before [`crate::project`] maps names into the shared project index.

use frigg_scip::stored;

/// Sentinel for an absent file-local ID.
pub(crate) const NONE: u32 = u32::MAX;

pub(crate) type Name = u32;
pub(crate) type ExprId = u32;
pub(crate) type LocalId = u32;
pub(crate) type FunctionId = u32;
pub(crate) type TableId = u32;
pub(crate) type TypeId = u32;
pub(crate) type EntityId = u32;

/// Reserved expression IDs in every file.
pub(crate) const UNKNOWN: ExprId = 0;
pub(crate) const PLAIN: ExprId = 1;
/// Global assignments write fields of this table.
pub(crate) const GLOBALS: ExprId = 2;

/// Reserved type ID for an unknown type.
pub(crate) const ANY: TypeId = 0;

stored! {
    /// Slice of a flat fact list, identified by the containing field.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub(crate) struct List {
        pub start: u32,
        pub length: u32,
    }

    /// Each global or field occurrence has its own expression ID for source mapping.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Expr {
        Unknown,
        /// A fieldless value such as `nil`, a number or a boolean.
        Plain,
        Globals,
        /// Literal name ID, or [`NONE`] if the string content is unknown.
        Text(Name),
        /// A computed string that ends with this text.
        Ending(Name),
        Local(LocalId),
        Global(Name),
        Table(TableId),
        Function(FunctionId),
        Field { base: ExprId, name: Name },
        /// Keep the computed key so a call can check it against a map signature.
        Element { base: ExprId, index: ExprId },
        Call(Call),
        /// Additional return position beyond the call's first result.
        Result { call: ExprId, position: u32 },
        /// Iterator result bound to a `for` variable.
        Step { iterator: ExprId, position: u32 },
        /// `one or other`.
        Either { one: ExprId, other: ExprId },
        Typed(TypeId),
        /// Expected type for a table argument. Position includes implicit `self`.
        Parameter { callee: ExprId, position: u32 },
        /// Expected element type of a list literal or an indexed field assignment.
        ExpectedElement(ExprId),
        /// Field of the enclosing constructor's expected type or declared class.
        ExpectedField { table: ExprId, name: Name },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Call {
        pub callee: ExprId,
        /// In [`Facts::values`].
        pub arguments: List,
        /// Method syntax inserts the receiver before the explicit arguments.
        pub is_method: bool,
        pub is_top_level: bool,
        /// Direct initializer or return without short-circuiting expressions.
        pub is_direct: bool,
        /// Entity receiving the result, or [`NONE`] if unnamed.
        pub entity: EntityId,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum LocalKind {
        Variable,
        /// Only a unique formal annotation constrains a caller. `Local::ty`
        /// can also come from an assignment inside the function body.
        Parameter { has_input_type: bool },
        /// `self` in a function that is declared with `:`.
        Receiver,
        Step,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Local {
        pub name: Name,
        pub kind: LocalKind,
        /// Assigned expression IDs in [`Facts::values`].
        pub values: List,
        pub ty: TypeId,
        pub entity: EntityId,
        /// Includes writes of scalars such as `nil`, which `values` omits.
        pub is_reassigned: bool,
        /// A conditional initializer writes this local back to its source field.
        pub writes_back: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Function {
        pub entity: EntityId,
        /// Local IDs in [`Facts::values`], including implicit `self` first for `:` methods.
        pub parameters: List,
        /// In [`Facts::returns`].
        pub returns: List,
        /// Table receiving the function as a field.
        pub owner: ExprId,
        /// Annotated results in [`Facts::type_lists`]. Alternatives such as
        /// `given or function() end` can share a result list.
        pub types: List,
        pub takes_self: bool,
        /// Unconditional `function ...` declaration in the module body.
        pub is_module_declaration: bool,
        /// Includes bare and conditional returns, which inferred values can omit.
        pub has_indirect_return: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Returned {
        pub position: u32,
        pub value: ExprId,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Table {
        pub entity: EntityId,
        pub is_top_level: bool,
        pub is_empty: bool,
        /// Class annotation on the receiving variable.
        pub class: Name,
        /// Expression for the annotated type expected at this constructor, or [`NONE`].
        pub expected: ExprId,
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
        /// Unconditional module assignment of a literal table, call or field read.
        Direct,
        /// `a.b = value`.
        Assigned,
        /// `a[b] = value`, where `b` can be any name.
        Computed,
        /// `global b` without a value.
        Declared,
    }

    /// Field or global assignment, including annotation-only declarations.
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
        Plain,
        Text,
        /// A class or an alias, with arguments in [`Facts::type_lists`].
        Named { name: Name, arguments: List },
        /// A type parameter of the function.
        Parameter(Name),
        /// A homogeneous array written `T[]`, distinct from a map or tuple.
        Array(TypeId),
        /// A map or tuple. Only `table<string, fun(...)>` has positional inputs.
        Values { value: TypeId, string_inputs: List },
        /// Union alternatives in [`Facts::type_lists`].
        OneOf(List),
        /// A function with these results, in [`Facts::type_lists`].
        Function(List),
        /// `{ name: type }`, with a [`Set`] for every field.
        Shape,
        /// Class named by a string argument.
        Quoted(Name),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Class {
        pub name: Name,
        /// In [`Facts::type_lists`].
        pub parents: List,
        /// Initializer call for the variable bound to this class, if any.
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

    /// One component of a hierarchical SCIP symbol.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Entity {
        /// Parents precede children; entity zero represents the file.
        pub parent: EntityId,
        pub name: Name,
        /// Ordinal among siblings sharing a name and kind.
        pub position: u32,
        pub kind: EntityKind,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum EntityKind {
        Function,
        Table,
        Variable,
    }

    /// Position-independent input to project evaluation.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Facts {
        pub(crate) names: Vec<Box<str>>,
        pub(crate) exprs: Vec<Expr>,
        pub(crate) values: Vec<ExprId>,
        pub(crate) locals: Vec<Local>,
        /// Function zero represents the entire file.
        pub(crate) functions: Vec<Function>,
        pub(crate) returns: Vec<Returned>,
        /// Includes bare returns, which contribute no expressions to `returns`.
        pub(crate) module_returns: u32,
        /// Local function named by the final, unconditional `return`, if any.
        pub(crate) function_export: Option<LocalId>,
        /// Returned table literal and its unconditional inline `__call` metatable.
        pub(crate) callable_export: Option<(TableId, TableId)>,
        /// Module table literals paired with the `@type` on their return statement.
        pub(crate) contracts: Vec<(ExprId, TypeId)>,
        pub(crate) tables: Vec<Table>,
        pub(crate) sets: Vec<Set>,
        pub(crate) types: Vec<Type>,
        pub(crate) type_lists: Vec<u32>,
        /// Class ID, field name (`NONE` for an index signature), and positional
        /// input types in `type_lists`. An incompatible index has no inputs.
        pub(crate) field_parameters: Vec<(u32, Name, List)>,
        pub(crate) classes: Vec<Class>,
        pub(crate) aliases: Vec<Alias>,
        pub(crate) entities: Vec<Entity>,
        /// Names left open during lowering regardless of project resolution.
        pub(crate) open: Vec<Name>,
        /// Directories that the file adds to the search path, such as `src` from `src/?.lua`.
        pub(crate) search: Vec<Name>,
        /// LuaLS `runtime.pathStrict` disables implicit directory searches.
        pub(crate) path_strict: bool,
        /// LuaRocks module names and package-relative paths.
        pub(crate) modules: Vec<Module>,
        /// The name in `---@meta name`, by which other files can load the file.
        pub(crate) meta: Name,
        /// Legacy `module` redirects globals to the module table.
        pub(crate) is_old_module: bool,
        /// Environment changes may redirect global reads and writes to arbitrary tables.
        pub(crate) has_environment: bool,
        /// Lowering skipped deeply nested code, so declarations may be incomplete.
        pub(crate) is_cut: bool,
    }
}

impl List {
    pub(crate) fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.start as usize + self.length as usize
    }
}

impl Facts {
    /// Initializes reserved IDs, including the file's implicit top-level function.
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
                is_module_declaration: false,
                has_indirect_return: false,
            }],
            meta: NONE,
            ..Self::default()
        }
    }

    /// Work units used to scale evaluation and link budgets, not a byte count.
    pub(crate) fn size(&self) -> usize {
        self.exprs.len() + 2 * self.sets.len() + 2 * self.locals.len() + self.functions.len()
    }

    pub(crate) fn initializer(&self, id: LocalId) -> Option<ExprId> {
        let local = self.locals[id as usize];
        let [value] = self.values[local.values.range()] else {
            return None;
        };
        (local.kind == LocalKind::Variable && !local.is_reassigned && local.ty == NONE)
            .then_some(value)
    }

    /// A single unconditional result, optionally named by a stable local.
    pub(crate) fn direct_result(&self, id: FunctionId) -> Option<Expr> {
        let function = self.functions[id as usize];
        let [result] = self.returns[function.returns.range()] else {
            return None;
        };
        if function.has_indirect_return {
            return None;
        }
        Some(match self.exprs[result.value as usize] {
            Expr::Local(local) => self.exprs[self.initializer(local)? as usize],
            expr => expr,
        })
    }

    /// Only a single direct function assignment qualifies.
    pub(crate) fn assigned_function(&self, local: LocalId) -> Option<FunctionId> {
        let [value] = self.values[self.locals[local as usize].values.range()] else {
            return None;
        };
        match self.exprs[value as usize] {
            Expr::Function(id) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn text(&self, name: Name) -> &str {
        self.names.get(name as usize).map_or("", |name| name)
    }

    /// Validates cached indices, reserved entries and list bounds before reuse.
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
        // Limit aggregate list lengths too: overlapping slices in corrupt cached facts
        // can multiply traversal work even when every individual slice is in bounds.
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
            | Type::Values {
                string_inputs: list,
                ..
            }
            | Type::OneOf(list)
            | Type::Function(list) => Some(*list),
            _ => None,
        });
        let parents = self.classes.iter().map(|class| class.parents);
        let parameters = self.field_parameters.iter().map(|&(_, _, list)| list);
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
            && total(
                &mut type_parts.chain(parents).chain(parameters),
                self.type_lists.len(),
            )
            && self.field_parameters.iter().all(|&(class, field, inputs)| {
                is_in(class, self.classes.len()) && name(field) && types(inputs)
            })
            && self.type_lists.iter().all(|id| ty(*id))
            && (0..).zip(&self.exprs).all(|(id, one)| match *one {
                Expr::Unknown | Expr::Plain | Expr::Globals => id < 3,
                Expr::Text(text) | Expr::Ending(text) => name(text),
                Expr::Local(id) => local(id),
                Expr::Global(text) => real_name(text),
                Expr::Table(id) => is_in(id, self.tables.len()),
                Expr::Function(id) => is_in(id, self.functions.len()),
                Expr::Field { base, name: text } => base < id && real_name(text),
                Expr::Element { base, index } => base < id && index < id,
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
                Expr::Parameter { callee, .. } => callee < id,
                Expr::ExpectedElement(list) => {
                    list < id
                        && matches!(
                            self.exprs[list as usize],
                            Expr::Table(_) | Expr::Field { .. }
                        )
                }
                Expr::ExpectedField { table, name } => {
                    table < id
                        && matches!(self.exprs[table as usize], Expr::Table(_))
                        && real_name(name)
                }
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
            && self.function_export.is_none_or(local)
            && self.callable_export.is_none_or(|(table, meta)| {
                is_in(table, self.tables.len()) && is_in(meta, self.tables.len())
            })
            && self.contracts.iter().all(|&(table, contract)| {
                matches!(self.exprs.get(table as usize), Some(Expr::Table(_))) && ty(contract)
            })
            && self.tables.iter().all(|table| {
                entity(table.entity)
                    && name(table.class)
                    && (table.expected == NONE || expr(table.expected))
            })
            && self.sets.iter().all(|set| {
                expr(set.table) && name(set.name) && expr(set.value) && some_type(set.ty)
            })
            && self.types.iter().all(|one| match *one {
                Type::Any | Type::Plain | Type::Text | Type::Shape => true,
                Type::Named {
                    name: text,
                    arguments,
                } => real_name(text) && types(arguments),
                Type::Array(id) => ty(id),
                Type::Values {
                    value,
                    string_inputs,
                } => {
                    ty(value)
                        && types(string_inputs)
                        && (string_inputs.length == 0
                            || matches!(self.types[value as usize], Type::Function(_)))
                }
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
