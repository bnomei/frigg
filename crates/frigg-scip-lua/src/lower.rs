//! Lowers Lua syntax to file-local [`Facts`] and source spans, resolving lexical bindings.

use frigg_scip::Budget;
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::annotations::{AllNotes, Notes, read_notes};
use crate::facts::{
    Call, Entity, EntityId, EntityKind, Expr, ExprId, Facts, Function, FunctionId, GLOBALS, List,
    Local, LocalId, LocalKind, Module, NONE, Name, PLAIN, Returned, Set, SetKind, Table, TableId,
    Type, TypeId, UNKNOWN,
};
use crate::syntax::{Kind, NodeExt, Span, parse};

/// Number of independently tracked return positions.
pub(crate) const MAX_RESULTS: u32 = 8;

/// Byte limit for string literals used as field or module names.
const MAX_TEXT: usize = 200;

/// Source spans indexed in parallel with the corresponding [`Facts`] lists.
#[derive(Debug, Default)]
pub(crate) struct Places {
    /// Field and global names or string content, not the entire expression.
    pub exprs: Vec<Span>,
    pub sets: Vec<Span>,
    pub types: Vec<Span>,
    pub classes: Vec<Span>,
    pub aliases: Vec<Span>,
    pub open: Vec<Span>,
    /// Local occurrences with a flag for declarations.
    pub locals: Vec<(Span, LocalId, bool)>,
    /// Label definitions and jumps share a label ID.
    pub labels: Vec<(Span, u32, bool)>,
}

#[derive(Debug, Clone, Copy)]
enum Binding {
    Local(LocalId),
    /// `global x` hides a local variable.
    Global,
}

#[derive(Debug, Default)]
struct Scope {
    names: Vec<Name>,
    labels: FxHashMap<Name, u32>,
}

/// Assignment context used to name tables and functions.
#[derive(Clone, Copy)]
struct Purpose<'n> {
    parent: EntityId,
    name: Name,
    owner: ExprId,
    notes: Option<&'n Notes>,
}

pub(crate) struct Lower<'a> {
    pub text: &'a str,
    pub facts: Facts,
    pub places: Places,
    pub notes: AllNotes,
    names: FxHashMap<&'a str, Name>,
    bindings: FxHashMap<Name, Vec<Binding>>,
    scopes: Vec<Scope>,
    /// First scope of the current function.
    function_scope: usize,
    /// Forward jumps with their originating scope index.
    jumps: Vec<(Span, Name, usize)>,
    label_count: u32,
    entities: FxHashMap<(EntityId, Name, EntityKind), u32>,
    /// Locals derived from the module name supplied to `require`.
    own_names: FxHashSet<LocalId>,
    /// Inline metatables installed by unconditional module statements.
    call_metatables: FxHashMap<LocalId, TableId>,
    assigned: Vec<(LocalId, ExprId)>,
    returned: Vec<(FunctionId, Returned)>,
    function: FunctionId,
    around: EntityId,
    pub budget: &'a Budget,
}

/// Returns paired facts and spans, or `None` if parsing failed.
pub(crate) fn lower(text: &str, budget: &Budget) -> Option<(Facts, Places)> {
    let tree = parse(text)?;
    let mut lower = Lower {
        text,
        facts: Facts::nothing(),
        places: Places::default(),
        notes: AllNotes::default(),
        names: FxHashMap::default(),
        bindings: FxHashMap::default(),
        scopes: Vec::new(),
        function_scope: 0,
        jumps: Vec::new(),
        label_count: 0,
        entities: FxHashMap::default(),
        own_names: FxHashSet::default(),
        call_metatables: FxHashMap::default(),
        assigned: Vec::new(),
        returned: Vec::new(),
        function: 0,
        around: 0,
        budget,
    };
    lower.places.exprs = vec![Span::default(); lower.facts.exprs.len()];
    lower.places.types = vec![Span::default(); lower.facts.types.len()];
    let root = tree.root_node();
    read_notes(&mut lower, root);
    lower.block(root);
    Some(lower.finish())
}

/// Extracts LuaRocks mappings such as `build = { modules = { ["name"] = "path" } }`.
pub(crate) fn read_manifest(text: &str, budget: &Budget) -> Option<Facts> {
    let mut out = Facts::nothing();
    let (facts, _) = lower(text, budget)?;
    let fields = |table: ExprId, name: &str| {
        let sets = facts.sets.iter().filter(move |set| set.table == table);
        let name = name.to_owned();
        let sets = sets.filter(|set| set.name != NONE);
        let mut found = sets.filter(|set| facts.text(set.name) == name);
        found.next().map(|set| set.value)
    };
    let Some(modules) = fields(GLOBALS, "build").and_then(|build| fields(build, "modules")) else {
        return Some(out);
    };
    for set in facts.sets.iter().filter(|set| set.table == modules) {
        if let Expr::Text(path) = facts.exprs[set.value as usize]
            && set.name != NONE
            && path != NONE
        {
            let mut add = |name: Name| {
                out.names.push(facts.text(name).into());
                out.names.len() as Name - 1
            };
            let module = Module {
                name: add(set.name),
                path: add(path),
            };
            out.modules.push(module);
        }
    }
    Some(out)
}

/// Extracts module search roots from LuaLS settings.
pub(crate) fn read_settings(text: &str) -> Facts {
    let mut out = Facts::nothing();
    let Ok(settings) = serde_json::from_str::<serde_json::Value>(text) else {
        return out;
    };
    out.path_strict = settings
        .get("runtime.pathStrict")
        .or_else(|| settings.get("runtime")?.get("pathStrict"))
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let nested = settings.get("runtime").and_then(|part| part.get("path"));
    let paths = settings.get("runtime.path").or(nested);
    for path in paths
        .and_then(|paths| paths.as_array())
        .into_iter()
        .flatten()
    {
        if let Some(root) = path.as_str().and_then(search_root) {
            out.names.push(root.into());
            out.search.push(out.names.len() as Name - 1);
        }
    }
    out
}

/// Recognize likely numeric indices such as `list[1]` and `list[#list + 1]`.
fn is_number(index: Option<Node<'_>>) -> bool {
    index.is_some_and(|index| match index.k() {
        Kind::Number | Kind::Unary => true,
        Kind::Binary => {
            let operator = index.child_by_field_name("operator");
            let operator = operator.map_or("", |operator| operator.kind());
            matches!(operator, "+" | "-" | "*" | "/" | "//" | "%" | "^")
        }
        _ => false,
    })
}

/// Extract a relative directory from a simple `?.lua` search pattern.
fn search_root(path: &str) -> Option<&str> {
    let root = path.trim().strip_suffix("?.lua")?;
    let root = root.trim_start_matches("./").trim_end_matches('/');
    (!root.starts_with('/') && !root.contains(['?', '%', '$', '\\', ':'])).then_some(root)
}

/// The grammar also accepts punctuation like `?` as an identifier.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        && chars.all(|c| c == '_' || c.is_alphanumeric())
}

impl<'a> Lower<'a> {
    pub(crate) fn name(&mut self, text: &str) -> Name {
        if let Some(name) = self.names.get(text) {
            return *name;
        }
        let start = text.as_ptr() as usize - self.text.as_ptr() as usize;
        let text = &self.text[start..start + text.len()];
        let name = self.facts.names.len() as Name;
        self.facts.names.push(text.into());
        self.names.insert(text, name);
        name
    }

    fn name_of(&mut self, node: Node<'_>) -> Name {
        self.name(node.text(self.text))
    }

    fn name_at(&mut self, span: Span) -> Name {
        self.name(&self.text[span.start as usize..span.end as usize])
    }

    pub(crate) fn add_expr(&mut self, expr: Expr) -> ExprId {
        self.add_expr_at(expr, Span::default())
    }

    fn add_expr_at(&mut self, expr: Expr, span: Span) -> ExprId {
        self.facts.exprs.push(expr);
        self.places.exprs.push(span);
        self.facts.exprs.len() as ExprId - 1
    }

    pub(crate) fn add_type(&mut self, ty: Type, span: Span) -> TypeId {
        self.facts.types.push(ty);
        self.places.types.push(span);
        self.facts.types.len() as TypeId - 1
    }

    pub(crate) fn type_list(&mut self, types: &[u32]) -> List {
        let start = self.facts.type_lists.len() as u32;
        self.facts.type_lists.extend(types);
        List {
            start,
            length: types.len() as u32,
        }
    }

    fn value_list(&mut self, values: &[u32]) -> List {
        let start = self.facts.values.len() as u32;
        self.facts.values.extend(values);
        List {
            start,
            length: values.len() as u32,
        }
    }

    fn entity(&mut self, parent: EntityId, name: Name, kind: EntityKind) -> EntityId {
        let count = self.entities.entry((parent, name, kind)).or_default();
        self.facts.entities.push(Entity {
            parent,
            name,
            position: *count,
            kind,
        });
        *count += 1;
        self.facts.entities.len() as EntityId - 1
    }

    fn finish(mut self) -> (Facts, Places) {
        self.assigned.sort_by_key(|(local, _)| *local);
        let mut assigned = self.assigned.iter().peekable();
        for (id, local) in (0..).zip(&mut self.facts.locals) {
            let start = self.facts.values.len() as u32;
            while let Some((_, value)) = assigned.next_if(|(other, _)| *other == id) {
                self.facts.values.push(*value);
            }
            local.values = List {
                start,
                length: self.facts.values.len() as u32 - start,
            };
        }
        if self.facts.module_returns == 1
            && !self.facts.has_environment
            && self.label_count == 0 // A jump could bypass the installation.
            && let Some(id) = self.facts.function_export
            && let Some(&meta) = self.call_metatables.get(&id)
        {
            let local = self.facts.locals[id as usize];
            if !local.is_reassigned
                && let [value] = self.facts.values[local.values.range()]
                && let Expr::Table(table) = self.facts.exprs[value as usize]
            {
                self.facts.callable_export = Some((table, meta));
            }
        }
        self.facts.function_export = self
            .facts
            .function_export
            .filter(|&id| self.facts.assigned_function(id).is_some());
        // A forward declaration and its implementation share a lexical binding,
        // not an annotation block. Require a single direct function assignment.
        if !self.notes.function_parameters.is_empty() {
            for (id, value) in self.assigned {
                let local = self.facts.locals[id as usize];
                if local.kind == LocalKind::Variable
                    && local.values.length == 1
                    && let Expr::Function(function) = self.facts.exprs[value as usize]
                    && let Some(types) = self.notes.function_parameters.get(&local.ty)
                {
                    let parameters = self.facts.functions[function as usize].parameters;
                    for (&id, &ty) in self.facts.values[parameters.range()].iter().zip(types) {
                        let parameter = &mut self.facts.locals[id as usize];
                        if parameter.ty == NONE && parameter.values.length == 0 {
                            parameter.ty = ty;
                        }
                    }
                }
            }
        }
        self.returned.sort_by_key(|(function, _)| *function);
        let mut returned = self.returned.iter().peekable();
        for (id, function) in (0..).zip(&mut self.facts.functions) {
            function.is_module_declaration &= self.label_count == 0;
            let start = self.facts.returns.len() as u32;
            while let Some((_, value)) = returned.next_if(|(other, _)| *other == id) {
                self.facts.returns.push(*value);
            }
            function.returns = List {
                start,
                length: self.facts.returns.len() as u32 - start,
            };
        }
        (self.facts, self.places)
    }

    // Variables

    fn open_scope(&mut self) {
        self.scopes.push(Scope::default());
    }

    fn close_scope(&mut self) {
        let Some(scope) = self.scopes.pop() else {
            return;
        };
        for name in scope.names {
            if let Some(bindings) = self.bindings.get_mut(&name) {
                bindings.pop();
            }
        }
        // Unresolved jumps may target labels in the enclosing scope.
        let level = self.scopes.len();
        let mut index = self.jumps.len();
        while index > 0 && self.jumps[index - 1].2 >= level && self.budget.spend(1) {
            index -= 1;
            let (span, name, _) = self.jumps[index];
            if let Some(label) = scope.labels.get(&name) {
                self.places.labels.push((span, *label, false));
                self.jumps.swap_remove(index);
            } else if level == self.function_scope {
                self.jumps.swap_remove(index);
            } else {
                self.jumps[index].2 = level - 1;
            }
        }
    }

    fn bind(&mut self, name: Name, binding: Binding) {
        self.bindings.entry(name).or_default().push(binding);
        if let Some(scope) = self.scopes.last_mut() {
            scope.names.push(name);
        }
    }

    fn declare(&mut self, name: Name, span: Span, kind: LocalKind, ty: TypeId) -> LocalId {
        let entity = self.entity(self.around, name, EntityKind::Variable);
        let id = self.facts.locals.len() as LocalId;
        self.facts.locals.push(Local {
            name,
            kind,
            values: List::default(),
            ty,
            entity,
            is_reassigned: false,
            writes_back: false,
        });
        if span != Span::default() {
            self.places.locals.push((span, id, true));
        }
        self.bind(name, Binding::Local(id));
        id
    }

    fn binding(&self, name: Name) -> Binding {
        let bindings = self.bindings.get(&name);
        let binding = bindings.and_then(|bindings| bindings.last());
        binding.copied().unwrap_or(Binding::Global)
    }

    /// A lexical `_ENV` redirects global names to table fields.
    fn environment(&mut self) -> Option<LocalId> {
        let name = *self.names.get("_ENV")?;
        match self.binding(name) {
            Binding::Local(local) => Some(local),
            Binding::Global => None,
        }
    }

    fn assign_global(&mut self, name: Name, span: Span, value: ExprId, kind: SetKind, ty: TypeId) {
        let table = match self.environment() {
            Some(local) => self.add_expr(Expr::Local(local)),
            None => GLOBALS,
        };
        self.facts.has_environment |= self.facts.text(name) == "_ENV";
        self.add_set(table, name, span, value, kind, ty);
    }

    fn add_set(
        &mut self,
        table: ExprId,
        name: Name,
        span: Span,
        value: ExprId,
        kind: SetKind,
        ty: TypeId,
    ) {
        self.facts.sets.push(Set {
            table,
            name,
            value,
            kind,
            ty,
        });
        self.places.sets.push(span);
    }

    // Statements

    /// The caller owns the enclosing scope.
    fn statements(&mut self, node: Node<'_>) {
        // A statement starting on the row where an error ends may be part of that error.
        let mut broken_row = usize::MAX;
        for statement in node.parts() {
            if statement.k() == Kind::Error {
                self.skip(statement);
                broken_row = statement.end_position().row;
            } else if statement.start_position().row == broken_row
                || statement.children().any(|child| child.k() == Kind::Error)
            {
                // `x += 1` looks like an assignment to `x`, and `local x: T = 1` like one to `T`.
                self.skip(statement);
            } else {
                self.statement(statement);
            }
        }
    }

    fn block(&mut self, node: Node<'_>) {
        self.open_scope();
        self.statements(node);
        self.close_scope();
    }

    fn body(&mut self, node: Node<'_>) {
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
    }

    fn skip(&mut self, node: Node<'_>) {
        for part in node.descendants() {
            if !self.budget.spend(1) {
                return;
            }
            if part.k() == Kind::Identifier {
                let name = self.name_of(part);
                self.facts.open.push(name);
                self.places.open.push(part.place());
            }
        }
    }

    /// A depth cutoff invalidates referenced locals and all return positions.
    fn leave_out(&mut self, node: Node<'_>) {
        self.facts.is_cut = true;
        let first = self.places.open.len();
        self.skip(node);
        for index in first..self.places.open.len() {
            if let Binding::Local(local) = self.binding(self.facts.open[index]) {
                self.assigned.push((local, UNKNOWN));
            }
        }
        // The skipped code could return any number of values.
        for position in 0..MAX_RESULTS {
            let value = UNKNOWN;
            self.returned
                .push((self.function, Returned { position, value }));
        }
    }

    fn statement(&mut self, node: Node<'_>) {
        let budget = self.budget;
        if budget.deeper(|| self.known_statement(node)).is_none() {
            self.leave_out(node);
        }
    }

    fn known_statement(&mut self, node: Node<'_>) {
        match node.k() {
            Kind::VariableDeclaration => self.variables(node),
            Kind::Assignment => self.assignment(node),
            Kind::FunctionDeclaration => self.function_declaration(node),
            Kind::ImplicitDeclaration => {}
            Kind::Call => {
                let id = self.expr(node);
                // Value inference also sees conditional calls and drops scalar alternatives.
                // Require a literal installer and function before trusting its result for calls.
                if self.scopes.len() == 1
                    && !node.has_error()
                    && let Expr::Call(call) = self.facts.exprs[id as usize]
                    && let Expr::Global(name) = self.facts.exprs[call.callee as usize]
                    && self.facts.text(name) == "setmetatable"
                    && let [base, meta] = self.facts.values[call.arguments.range()]
                    && let Expr::Local(local) = self.facts.exprs[base as usize]
                    && let Expr::Table(table) = self.facts.exprs[meta as usize]
                    && let Some(args) = node.part(Kind::Arguments)
                    && let Some(literal) = args.parts().nth(1)
                    && literal.k() == Kind::Table
                {
                    let mut fields = literal.parts();
                    if let (Some(field), None) = (fields.next(), fields.next())
                        && let Some(value) = field.child_by_field_name("value")
                        && value.k() == Kind::FunctionDefinition
                    {
                        self.call_metatables.insert(local, table);
                    }
                }
            }
            Kind::Do => self.body(node),
            Kind::While => {
                self.condition(node);
                self.body(node);
            }
            Kind::Repeat => {
                // A `repeat` body's locals remain visible in its `until` condition.
                self.open_scope();
                if let Some(body) = node.child_by_field_name("body") {
                    self.statements(body);
                }
                self.condition(node);
                self.close_scope();
            }
            Kind::If => self.if_statement(node),
            Kind::For => self.for_statement(node),
            Kind::Return => self.return_statement(node),
            Kind::Goto => {
                if let Some(label) = node.part(Kind::Identifier) {
                    let name = self.name_of(label);
                    self.jumps
                        .push((label.place(), name, self.scopes.len() - 1));
                }
            }
            Kind::Label => {
                if let Some(label) = node.part(Kind::Identifier) {
                    let name = self.name_of(label);
                    let number = self.label_count;
                    self.label_count += 1;
                    self.places.labels.push((label.place(), number, true));
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.labels.insert(name, number);
                    }
                }
            }
            _ => {}
        }
    }

    fn condition(&mut self, node: Node<'_>) {
        if let Some(condition) = node.child_by_field_name("condition") {
            self.expr(condition);
        }
    }

    fn if_statement(&mut self, node: Node<'_>) {
        self.condition(node);
        for part in node.parts() {
            match part.k() {
                Kind::Block => self.then_block(node, part),
                Kind::ElseIf => {
                    self.condition(part);
                    if let Some(body) = part.part(Kind::Block) {
                        self.then_block(part, body);
                    }
                }
                Kind::Else => {
                    if let Some(body) = part.part(Kind::Block) {
                        self.block(body);
                    }
                }
                _ => {}
            }
        }
    }

    /// `local x = obj.key; if not x then x = make(); obj.key = x end`.
    /// Require consecutive assignments in this block, not writes on separate paths.
    fn then_block(&mut self, branch: Node<'_>, block: Node<'_>) {
        let locals = self.assigned.len();
        let sets = self.facts.sets.len();
        self.block(block);
        let [(local, _)] = self.assigned[locals..] else {
            return;
        };
        let [set] = self.facts.sets[sets..] else {
            return;
        };
        let slot = self.facts.locals[local as usize];
        let guarded = branch
            .child_by_field_name("condition")
            .filter(|test| test.k() == Kind::Unary && test.has_token("not"))
            .and_then(|test| test.child_by_field_name("operand"));
        let assignments = block.parts().map(|statement| {
            let values = statement.part(Kind::ExpressionList)?;
            let value = values.parts().next()?;
            (statement.k() == Kind::Assignment).then_some(value.k())
        });
        if slot.kind != LocalKind::Variable
            || guarded.is_none_or(|var| var.text(self.text) != self.facts.text(slot.name))
            || !assignments.eq([Some(Kind::Call), Some(Kind::Identifier)])
        {
            return;
        }
        let expr = |id: ExprId| self.facts.exprs[id as usize];
        if let Some(&(source, read)) = self.assigned[..locals].last()
            && source == local
            && let Expr::Field { base, name } = expr(read)
            && matches!(expr(base), Expr::Local(_))
            && expr(base) == expr(set.table)
            && name == set.name
            && expr(set.value) == Expr::Local(local)
        {
            self.facts.locals[local as usize].writes_back = true;
        }
    }

    fn for_statement(&mut self, node: Node<'_>) {
        let Some(clause) = node.child_by_field_name("clause") else {
            return;
        };
        let mut variables = Vec::new();
        if clause.k() == Kind::ForNumeric {
            for part in clause.parts() {
                if part.field_name() == Some("name") {
                    variables.push((part, PLAIN));
                } else {
                    self.expr(part);
                }
            }
        } else {
            let mut iterator = UNKNOWN;
            if let Some(list) = clause.part(Kind::ExpressionList) {
                let mut exprs = Vec::new();
                for part in list.parts() {
                    exprs.push(self.expr(part));
                }
                iterator = exprs.first().copied().unwrap_or(UNKNOWN);
                if let Expr::Global(name) = self.facts.exprs[iterator as usize]
                    && self.facts.text(name) == "next"
                    && let Some(table) = exprs.get(1)
                {
                    // Model `next, table` as the default iterator from `pairs(table)`.
                    let arguments = self.value_list(&[*table]);
                    iterator = self.add_expr(Expr::Call(Call {
                        callee: iterator,
                        arguments,
                        is_method: false,
                        is_top_level: self.function == 0,
                        is_direct: false,
                        entity: NONE,
                    }));
                }
            }
            if let Some(list) = clause.part(Kind::VariableList) {
                for (index, part) in (0..).zip(list.parts()) {
                    let value = self.add_expr(Expr::Step {
                        iterator,
                        position: index,
                    });
                    variables.push((part, value));
                }
            }
        }
        let notes = self.notes.take(node, self.text);
        self.open_scope();
        for (index, (part, value)) in variables.into_iter().enumerate() {
            let name = self.name_of(part);
            let types = notes.as_ref().map(|notes| &notes.types);
            let ty = types.and_then(|types| types.get(index)).copied();
            let ty = ty.unwrap_or(NONE);
            let local = self.declare(name, part.place(), LocalKind::Step, ty);
            self.assigned.push((local, value));
        }
        self.body(node);
        self.close_scope();
    }

    fn return_statement(&mut self, node: Node<'_>) {
        if self.function == 0 {
            self.facts.module_returns += 1;
        }
        let list = node.part(Kind::ExpressionList);
        let body_depth = self.function_scope + if self.function == 0 { 1 } else { 2 };
        self.facts.functions[self.function as usize].has_indirect_return |= self.scopes.len()
            != body_depth
            || node.has_error()
            || !matches!(
                list.and_then(|list| list.parts().next())
                    .map(|part| part.k()),
                Some(Kind::Identifier | Kind::Call)
            );
        let Some(list) = list else {
            return;
        };
        let notes = self.notes.take(node, self.text);
        let returned = self.around_name("return");
        let types = self.facts.functions[self.function as usize].types;
        for (position, part) in (0..).zip(list.parts()) {
            let purpose = Purpose {
                parent: self.around,
                name: returned,
                owner: NONE,
                notes: notes.as_ref(),
            };
            let value = self.value(part, purpose);
            let index = position as usize;
            let explicit = notes.as_ref().and_then(|notes| notes.types.get(index));
            let result = self.facts.type_lists[types.range()].get(index);
            if self.function != 0
                && let Some(&ty) = explicit.or(result)
                && !part.has_error()
            {
                // A statement's `@type` describes this result, not the whole function.
                self.expect_table(value, Expr::Typed(ty));
            } else if self.function == 0
                && position == 0
                && !part.has_error()
                && let Some(&ty) = explicit
                && let Expr::Table(id) = self.facts.exprs[value as usize]
                && self.facts.tables[id as usize].class == NONE
            {
                // A module implements its contract; its exported keys still define symbols.
                self.facts.contracts.push((value, ty));
            } else if self.scopes.len() == 1
                && position == 0
                && part.k() == Kind::Identifier
                && !node.has_error()
                && let Expr::Local(id) = self.facts.exprs[value as usize]
            {
                self.facts.function_export = Some(id);
            }
            self.returned
                .push((self.function, Returned { position, value }));
        }
    }

    /// Interns a synthetic name that need not occur in the source.
    fn around_name(&mut self, word: &'static str) -> Name {
        if let Some(name) = self.names.get(word) {
            return *name;
        }
        let name = self.facts.names.len() as Name;
        self.facts.names.push(word.into());
        self.names.insert(word, name);
        name
    }

    /// Matches expressions to assignment targets, expanding the final result list.
    fn values<'n>(
        &mut self,
        node: Node<'_>,
        count: usize,
        mut purpose: impl FnMut(&mut Self, usize) -> Purpose<'n>,
    ) -> Vec<ExprId> {
        let mut values = Vec::with_capacity(count);
        if let Some(list) = node.part(Kind::ExpressionList) {
            for (index, part) in list.parts().enumerate() {
                let value = if index < count {
                    let purpose = purpose(self, index);
                    self.value(part, purpose)
                } else {
                    self.expr(part)
                };
                values.push(value);
            }
        }
        let given = values.len();
        values.truncate(count);
        if let Some(last) = values.last().copied()
            && given <= count
        {
            for number in 1..=(count - given) as u32 {
                let value = match self.facts.exprs[last as usize] {
                    Expr::Call(_) => self.add_expr(Expr::Result {
                        call: last,
                        position: number,
                    }),
                    Expr::Unknown => UNKNOWN,
                    _ => PLAIN,
                };
                values.push(value);
            }
        }
        values
    }

    /// Resolve all initializers before binding any `local` or `global` names.
    /// In `local x = x`, the read sees the previous binding of `x`.
    fn variables(&mut self, node: Node<'_>) {
        let is_global = node.has_token("global");
        let inner = node.part(Kind::Assignment).unwrap_or(node);
        let Some(list) = inner.part(Kind::VariableList) else {
            return;
        };
        let names = list.parts().filter(|part| part.k() == Kind::Identifier);
        let names = names.collect::<Vec<_>>();
        let notes = self.notes.take(node, self.text);
        let around = self.around;
        let values = self.values(inner, names.len(), |lower, index| Purpose {
            parent: around,
            name: lower.name_of(names[index]),
            owner: NONE,
            notes: notes.as_ref().filter(|_| index == 0),
        });
        let has_values = !values.is_empty();
        let list = inner.part(Kind::ExpressionList);
        let list = list.iter().flat_map(|list| list.parts());
        let is_own_name = list.take(names.len()).map(|value| self.is_own_name(value));
        let is_own_name = is_own_name.collect::<Vec<_>>();
        for (index, part) in names.into_iter().enumerate() {
            let name = self.name_of(part);
            let mut value = values.get(index).copied().unwrap_or(PLAIN);
            if let Some(module) = notes.as_ref().and_then(|notes| notes.module)
                && index == 0
            {
                value = self.required(module);
            }
            let ty = self.variable_type(notes.as_ref(), index, value);
            if is_global {
                let kind = match has_values {
                    true => SetKind::Assigned,
                    false => SetKind::Declared,
                };
                self.assign_global(name, part.place(), value, kind, ty);
                self.bind(name, Binding::Global);
                continue;
            }
            let local = self.declare(name, part.place(), LocalKind::Variable, ty);
            if value != PLAIN {
                self.assigned.push((local, value));
            }
            if is_own_name.get(index) == Some(&true) {
                self.own_names.insert(local);
            }
        }
    }

    /// A bounded prefix scan recognizes names derived from top-level `...`, the module
    /// name supplied by `require`.
    fn is_own_name(&self, node: Node<'_>) -> bool {
        node.descendants().take(40).any(|part| match part.k() {
            Kind::Vararg => self.function == 0,
            Kind::Identifier => {
                let name = self.names.get(part.text(self.text));
                let binding = name.map(|name| self.binding(*name));
                matches!(binding, Some(Binding::Local(local)) if self.own_names.contains(&local))
            }
            _ => false,
        })
    }

    /// Children project from this literal's expectation, not its inferred value.
    fn expect_table(&mut self, value: ExprId, expectation: Expr) {
        if let Expr::Table(id) = self.facts.exprs[value as usize]
            && !self.facts.tables[id as usize].is_empty
            && self.facts.tables[id as usize].class == NONE
        {
            let expected = self.add_expr(expectation);
            self.facts.tables[id as usize].expected = expected;
        }
    }

    fn variable_type(&mut self, notes: Option<&Notes>, index: usize, value: ExprId) -> TypeId {
        let Some(notes) = notes else {
            return NONE;
        };
        if let Some(ty) = notes.types.get(index) {
            self.expect_table(value, Expr::Typed(*ty));
            return *ty;
        }
        match notes.class {
            Some(class) if index == 0 => {
                let is_call = matches!(self.facts.exprs[value as usize], Expr::Call(_));
                let class = &mut self.facts.classes[class as usize];
                if is_call {
                    class.value = value;
                }
                let name = class.name;
                self.add_type(
                    Type::Named {
                        name,
                        arguments: List::default(),
                    },
                    Span::default(),
                )
            }
            _ => NONE,
        }
    }

    /// Model `@module` as a synthetic `require` call.
    fn required(&mut self, module: Name) -> ExprId {
        let name = self.around_name("require");
        let callee = self.add_expr(Expr::Global(name));
        let text = self.add_expr(Expr::Text(module));
        let arguments = self.value_list(&[text]);
        self.add_expr(Expr::Call(Call {
            callee,
            arguments,
            is_method: false,
            is_top_level: self.function == 0,
            is_direct: false,
            entity: NONE,
        }))
    }

    fn assignment(&mut self, node: Node<'_>) {
        let Some(list) = node.part(Kind::VariableList) else {
            return;
        };
        let targets = list.parts().collect::<Vec<_>>();
        let notes = self.notes.take(node, self.text);
        let mut tables = Vec::with_capacity(targets.len());
        for target in &targets {
            tables.push(self.target(*target));
        }
        let around = self.around;
        let values = self.values(node, targets.len(), |lower, index| Purpose {
            parent: around,
            name: lower.path_name(targets[index]),
            owner: tables[index].map_or(NONE, |(table, ..)| table),
            notes: notes.as_ref().filter(|_| index == 0),
        });
        let mut targeted = tables.iter().flatten();
        if targeted.any(|(table, name, ..)| self.is_search_path(*table, *name)) {
            self.look_at_search_path(node);
        }
        // `and` drops its left operand during lowering. Keep the distinction
        // between a direct alias and one that may instead be a scalar.
        let assignment = if self.scopes.len() == 1
            && self.facts.module_returns == 0
            && self.jumps.is_empty() // No earlier goto can skip this assignment.
            && targets.len() == 1
            && !node.has_error()
            && let Some(value) = node
                .part(Kind::ExpressionList)
                .and_then(|list| list.parts().next())
            && matches!(value.k(), Kind::Table | Kind::Call | Kind::DotIndex)
        {
            SetKind::Direct
        } else {
            SetKind::Assigned
        };
        for (index, target) in targets.into_iter().enumerate() {
            let value = values.get(index).copied().unwrap_or(PLAIN);
            let ty = self.variable_type(notes.as_ref(), index, value);
            if let Some((table, name, span, _)) = tables[index] {
                let numeric = name == NONE && is_number(target.child_by_field_name("field"));
                // Only use explicit element types: inferred elements can include this literal.
                if numeric && ty == NONE && !target.has_error() {
                    let list = self.facts.exprs[table as usize];
                    if let Expr::Local(local) = list
                        && let array = self.facts.locals[local as usize].ty
                        && let Some(&(Type::Array(element) | Type::Values { value: element, .. })) =
                            self.facts.types.get(array as usize)
                        && matches!(
                            self.facts.types[element as usize],
                            Type::Named { .. } | Type::Shape
                        )
                    {
                        self.expect_table(value, Expr::Typed(element));
                    } else if let Expr::Field { base, .. } = list
                        && let Expr::Local(local) = self.facts.exprs[base as usize]
                        && self.facts.locals[local as usize].ty != NONE
                    {
                        // Resolve `out.items[1] = { ... }` against the field declaration at evaluation.
                        self.expect_table(value, Expr::ExpectedElement(table));
                    }
                }
                let kind = match name == NONE && !numeric {
                    true => SetKind::Computed,
                    false => assignment,
                };
                self.add_set(table, name, span, value, kind, ty);
            } else if target.k() == Kind::Identifier {
                let name = self.name_of(target);
                match self.binding(name) {
                    Binding::Local(local) => {
                        self.places.locals.push((target.place(), local, false));
                        self.facts.locals[local as usize].is_reassigned = true;
                        if value != PLAIN {
                            self.assigned.push((local, value));
                        }
                        let known = &mut self.facts.locals[local as usize].ty;
                        if *known == NONE {
                            *known = ty;
                        }
                    }
                    Binding::Global => {
                        self.assign_global(name, target.place(), value, assignment, ty);
                    }
                }
            }
        }
    }

    fn is_search_path(&self, table: ExprId, name: Name) -> bool {
        self.facts.text(name) == "path"
            && matches!(self.facts.exprs[table as usize],
                Expr::Global(name) if self.facts.text(name) == "package")
    }

    /// `package.path = "src/?.lua;" .. package.path`.
    fn look_at_search_path(&mut self, node: Node<'_>) {
        for part in node.descendants() {
            if !self.budget.spend(1) {
                return;
            }
            if part.k() != Kind::StringContent {
                continue;
            }
            let text = &self.text[part.byte_range()];
            for root in text.split(';').filter_map(search_root) {
                let root = self.name(root);
                self.facts.search.push(root);
            }
        }
    }

    /// Owner, field name and span, and the index expression for computed keys.
    fn target(&mut self, node: Node<'_>) -> Option<(ExprId, Name, Span, ExprId)> {
        let table = node.child_by_field_name("table");
        match node.k() {
            Kind::DotIndex | Kind::MethodIndex => {
                let table = self.expr(table?);
                let field = node.child_by_field_name("field");
                let field = field.or_else(|| node.child_by_field_name("method"))?;
                Some(self.field_target(table, self.name_span(node, field)))
            }
            Kind::BracketIndex => {
                let table = self.expr(table?);
                let index = node.child_by_field_name("field")?;
                if let Some(content) = self.plain_text(index) {
                    return Some(self.field_target(table, content));
                }
                Some((table, NONE, Span::default(), self.expr(index)))
            }
            Kind::Identifier => None,
            _ => {
                self.expr(node);
                None
            }
        }
    }

    fn field_target(&mut self, table: ExprId, span: Span) -> (ExprId, Name, Span, ExprId) {
        let name = self.name_at(span);
        // `_G.x` is the global variable `x`.
        match self.facts.exprs[table as usize] {
            Expr::Global(table) if self.facts.text(table) == "_G" => (GLOBALS, name, span, NONE),
            _ => (table, name, span, NONE),
        }
    }

    /// Only short, unescaped strings have a usable name span.
    fn plain_text(&mut self, node: Node<'_>) -> Option<Span> {
        if node.k() != Kind::String {
            return None;
        }
        let content = node.part(Kind::StringContent)?;
        let is_plain =
            content.children().next().is_none() && content.byte_range().len() <= MAX_TEXT;
        is_plain.then(|| content.place())
    }

    fn path_name(&mut self, node: Node<'_>) -> Name {
        let text = node.text(self.text);
        let is_path = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':');
        if text.len() <= 100 && text.bytes().all(is_path) {
            return self.name(text);
        }
        let last = node.child_by_field_name("field");
        match last.filter(|last| last.k() == Kind::Identifier) {
            Some(last) => self.name_of(last),
            None => NONE,
        }
    }

    fn function_declaration(&mut self, node: Node<'_>) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let notes = self.notes.take(node, self.text);
        let path = self.path_name(name);
        let purpose = Purpose {
            parent: self.around,
            name: path,
            owner: NONE,
            notes: notes.as_ref(),
        };
        if name.k() != Kind::Identifier {
            let Some((table, field, span, _)) = self.target(name) else {
                return;
            };
            let purpose = Purpose {
                owner: table,
                ..purpose
            };
            let is_method = name.k() == Kind::MethodIndex;
            let value = self.function(node, is_method, purpose);
            return self.add_set(table, field, span, value, SetKind::Function, NONE);
        }
        let field = self.name_of(name);
        if node.has_token("local") {
            // Bind before lowering the body to support recursion.
            let local = self.declare(field, name.place(), LocalKind::Variable, NONE);
            let value = self.function(node, false, purpose);
            self.assigned.push((local, value));
            return;
        }
        if node.has_token("global") {
            self.bind(field, Binding::Global);
        }
        let binding = self.binding(field);
        if let Binding::Local(local) = binding {
            self.places.locals.push((name.place(), local, false));
            self.facts.locals[local as usize].is_reassigned = true;
        }
        let value = self.function(node, false, purpose);
        match binding {
            Binding::Local(local) => self.assigned.push((local, value)),
            Binding::Global => {
                self.assign_global(field, name.place(), value, SetKind::Function, NONE);
            }
        }
    }

    // Expressions

    fn expr(&mut self, node: Node<'_>) -> ExprId {
        let purpose = Purpose {
            parent: self.around,
            name: NONE,
            owner: NONE,
            notes: None,
        };
        self.value(node, purpose)
    }

    fn value(&mut self, node: Node<'_>, purpose: Purpose<'_>) -> ExprId {
        let budget = self.budget;
        let cast = self.notes.take_cast(node);
        let value = budget.deeper(|| self.known_value(node, purpose));
        let value = value.unwrap_or_else(|| {
            self.leave_out(node);
            UNKNOWN
        });
        cast.map_or(value, |ty| self.add_expr(Expr::Typed(ty)))
    }

    fn known_value(&mut self, node: Node<'_>, purpose: Purpose<'_>) -> ExprId {
        match node.k() {
            Kind::Nil | Kind::True | Kind::False | Kind::Number => PLAIN,
            Kind::String => {
                let span = self.plain_text(node);
                let text = span.map_or(NONE, |span| {
                    self.name(&self.text[span.start as usize..span.end as usize])
                });
                self.add_expr_at(Expr::Text(text), span.unwrap_or_default())
            }
            Kind::Identifier => self.variable(node),
            Kind::Parenthesized => {
                let inner = node.parts().next();
                let value = inner.map_or(UNKNOWN, |inner| self.value(inner, purpose));
                match self.facts.exprs[value as usize] {
                    // Parentheses suppress additional results.
                    Expr::Call(_) => self.add_expr(Expr::Result {
                        call: value,
                        position: 0,
                    }),
                    _ => value,
                }
            }
            Kind::DotIndex | Kind::BracketIndex | Kind::MethodIndex => self.index(node),
            Kind::Call => self.call(node, purpose),
            Kind::Table => self.table(node, purpose),
            Kind::FunctionDefinition => {
                let inline = self.notes.take_function(node, self.text);
                let notes = purpose.notes.or(inline.as_ref());
                self.function(node, false, Purpose { notes, ..purpose })
            }
            Kind::Binary => self.binary(node, purpose),
            Kind::Unary => {
                if let Some(operand) = node.child_by_field_name("operand") {
                    self.expr(operand);
                }
                PLAIN
            }
            Kind::Vararg => UNKNOWN,
            _ => {
                self.skip(node);
                UNKNOWN
            }
        }
    }

    /// LuaLS `f?()` and `t.f?()` include `?` in the final identifier. Only split
    /// it from the callee of an intact call with an adjacent argument list.
    fn name_span(&self, expr: Node<'_>, name: Node<'_>) -> Span {
        let mut span = name.place();
        if let Some(base) = name.text(self.text).strip_suffix('?')
            && is_identifier(base)
            && let Some(call) = expr.parent()
            && call.k() == Kind::Call
            && !call.has_error()
            && let Some(args) = call.child_by_field_name("arguments")
            && args.start_byte() == name.end_byte()
            && args.text(self.text).starts_with('(')
        {
            span.end -= 1;
        }
        span
    }

    fn variable(&mut self, node: Node<'_>) -> ExprId {
        let span = self.name_span(node, node);
        let name = self.name_at(span);
        match self.binding(name) {
            Binding::Local(local) => self.local_read(local, span),
            Binding::Global => match self.environment() {
                Some(local) => {
                    let table = self.add_expr(Expr::Local(local));
                    self.add_expr_at(Expr::Field { base: table, name }, span)
                }
                None => self.add_expr_at(Expr::Global(name), span),
            },
        }
    }

    fn local_read(&mut self, local: LocalId, span: Span) -> ExprId {
        self.places.locals.push((span, local, false));
        self.add_expr_at(Expr::Local(local), span)
    }

    /// A contiguous LuaLS `?.field` suffix starting at the end of the receiver.
    fn optional_field<'t>(&self, node: Node<'t>, start: usize) -> Option<(Node<'t>, Span)> {
        if node.k() != Kind::DotIndex || node.has_error() {
            return None;
        }
        let field = node.child_by_field_name("field")?;
        let span = self.name_span(node, field);
        (self.text.get(start..field.start_byte()) == Some("?.")
            && is_identifier(&self.text[span.start as usize..span.end as usize]))
        .then_some((field, span))
    }

    fn index(&mut self, node: Node<'_>) -> ExprId {
        // In `opts?.flags` the lexer includes `?` in the table identifier. Only
        // split it for a read through a bound local; normal field lookup decides certainty.
        if node.k() == Kind::DotIndex
            && let Some(table) = node.child_by_field_name("table")
            && table.k() == Kind::Identifier
            && let Some(receiver) = table.text(self.text).strip_suffix('?')
            && is_identifier(receiver)
            && let Some((_, field)) = self.optional_field(node, table.end_byte() - 1)
            && let Some(&name) = self.names.get(receiver)
            && let Binding::Local(local) = self.binding(name)
        {
            let mut span = table.place();
            span.end -= 1;
            let base = self.local_read(local, span);
            let name = self.name_at(field);
            return self.add_expr_at(Expr::Field { base, name }, field);
        }
        match self.target(node) {
            Some((GLOBALS, name, span, _)) => self.add_expr_at(Expr::Global(name), span),
            Some((base, NONE, _, index)) => self.add_expr(Expr::Element { base, index }),
            Some((base, name, span, _)) => self.add_expr_at(Expr::Field { base, name }, span),
            None => UNKNOWN,
        }
    }

    fn call(&mut self, node: Node<'_>, purpose: Purpose<'_>) -> ExprId {
        let Some(name) = node.child_by_field_name("name") else {
            return UNKNOWN;
        };
        let callee = self.expr(name);
        let is_method = name.k() == Kind::MethodIndex;
        let function = match self.facts.exprs[callee as usize] {
            Expr::Global(name) => name,
            Expr::Local(local) => self.facts.locals[local as usize].name,
            _ => NONE,
        };
        let constructor = match self.facts.exprs[callee as usize] {
            Expr::Field { name, .. } => self.facts.text(name),
            _ => self.facts.text(function),
        };
        let names_first = crate::project::CLASS_FACTORIES.contains(&constructor)
            || matches!(self.facts.exprs[callee as usize], Expr::Global(_))
                && matches!(constructor, "setmetatable" | "assert");
        // `and` lowers to its right-hand value. Do not mistake a conditional
        // initializer or metatable argument for definite factory evidence.
        let mut is_direct = purpose.name != NONE
            && (purpose.owner == NONE || self.scopes.len() == 1)
            && !node.has_error()
            && node.parent().is_some_and(|p| p.k() == Kind::ExpressionList)
            && matches!(name.k(), Kind::Identifier | Kind::DotIndex);
        let mut arguments = Vec::new();
        if let Some(list) = node.child_by_field_name("arguments") {
            let mut parts = list.parts().peekable();
            while let Some(part) = parts.next() {
                is_direct &= matches!(part.k(), Kind::Identifier | Kind::Table | Kind::String);
                // LuaLS `items[i]?.field` splits into ERROR(items[i]) and `?.field`.
                // Visit only an intact receiver and keep one unknown argument.
                if part.is_error()
                    && let Some(index) = part.part(Kind::BracketIndex)
                    && index.byte_range() == part.byte_range()
                    && !index.has_error()
                    && let Some(suffix) = parts.peek()
                    && let Some((field, _)) = self.optional_field(*suffix, index.end_byte())
                {
                    parts.next();
                    self.expr(index);
                    self.skip(field);
                    arguments.push(UNKNOWN);
                    continue;
                }
                // Keep the name in `Child = Base:extend { .. }`, but ordinary
                // arguments must not inherit the result's name or class annotation.
                let value = if names_first && arguments.is_empty() && part.k() == Kind::Table {
                    self.value(
                        part,
                        Purpose {
                            owner: NONE,
                            ..purpose
                        },
                    )
                } else {
                    self.expr(part)
                };
                if !node.has_error() && matches!(part.k(), Kind::Table | Kind::Parenthesized) {
                    let position = arguments.len() as u32 + u32::from(is_method);
                    self.expect_table(value, Expr::Parameter { callee, position });
                }
                arguments.push(value);
            }
        }
        match self.facts.text(function) {
            "module" if !arguments.is_empty() => self.facts.is_old_module = true,
            "setfenv" => self.facts.has_environment = true,
            _ => {}
        }
        let entity = match purpose.name {
            NONE => NONE,
            name => self.entity(purpose.parent, name, EntityKind::Table),
        };
        let arguments = self.value_list(&arguments);
        self.add_expr(Expr::Call(Call {
            callee,
            arguments,
            is_method,
            is_top_level: self.function == 0,
            is_direct,
            entity,
        }))
    }

    fn table(&mut self, node: Node<'_>, purpose: Purpose<'_>) -> ExprId {
        let entity = self.entity(purpose.parent, purpose.name, EntityKind::Table);
        let class = purpose.notes.and_then(|notes| notes.class);
        let class = class.map(|class| self.facts.classes[class as usize].name);
        let id = self.facts.tables.len() as u32;
        self.facts.tables.push(Table {
            entity,
            is_top_level: self.function == 0,
            is_empty: true,
            class: class.unwrap_or(NONE),
            expected: NONE,
        });
        let table = self.add_expr(Expr::Table(id));
        let mut element = None;
        let mut fields = node.parts().peekable();
        while let Some(field) = fields.next() {
            if field.k() == Kind::Error {
                self.skip(field);
                continue;
            }
            self.facts.tables[id as usize].is_empty = false;
            let notes = self.notes.take(field, self.text);
            let key = field.child_by_field_name("name");
            let is_name = field
                .children()
                .next()
                .is_some_and(|first| first.kind() != "[");
            let mut kind = SetKind::Key;
            let (name, span) = match key {
                Some(key) if is_name && key.k() == Kind::Identifier => {
                    (self.name_of(key), key.place())
                }
                Some(key) => match self.plain_text(key) {
                    Some(span) => {
                        let text = &self.text[span.start as usize..span.end as usize];
                        (self.name(text), span)
                    }
                    None => {
                        self.expr(key);
                        if !is_number(Some(key)) {
                            kind = SetKind::Computed;
                        }
                        (NONE, Span::default())
                    }
                },
                None => (NONE, Span::default()),
            };
            let Some(value) = field.child_by_field_name("value") else {
                continue;
            };
            let purpose = Purpose {
                parent: entity,
                name,
                owner: table,
                notes: notes.as_ref(),
            };
            let is_literal = matches!(value.k(), Kind::Table | Kind::Parenthesized);
            let value = self.value(value, purpose);
            let ty = self.variable_type(notes.as_ref(), 0, value);
            // The parent's expectation arrives after its children have been lowered.
            // Preserve explicit annotations and share one projection per list.
            if is_literal && ty == NONE && name != NONE && !field.has_error() {
                self.expect_table(value, Expr::ExpectedField { table, name });
            } else if is_literal
                && key.is_none()
                && ty == NONE
                && let Expr::Table(child) = self.facts.exprs[value as usize]
                && !self.facts.tables[child as usize].is_empty
            {
                let expected =
                    element.get_or_insert_with(|| self.add_expr(Expr::ExpectedElement(table)));
                self.facts.tables[child as usize].expected = *expected;
            }
            let is_call = matches!(self.facts.exprs[value as usize], Expr::Call(_));
            if key.is_none() && is_call && fields.peek().is_none() {
                kind = SetKind::Rest;
            }
            self.add_set(table, name, span, value, kind, ty);
        }
        table
    }

    fn binary(&mut self, node: Node<'_>, purpose: Purpose<'_>) -> ExprId {
        // Walk one-sided operator chains iteratively to bound stack use.
        let operator = |node: Node<'_>| {
            let operator = node.child_by_field_name("operator");
            operator.map_or("", |operator| operator.kind())
        };
        let own = operator(node);
        let mut operands = Vec::new();
        if own == ".." {
            let mut rest = node;
            loop {
                operands.extend(rest.child_by_field_name("left"));
                match rest.child_by_field_name("right") {
                    Some(right) if right.k() == Kind::Binary && operator(right) == own => {
                        rest = right;
                    }
                    right => {
                        operands.extend(right);
                        break;
                    }
                }
            }
        } else {
            let mut rest = node;
            loop {
                operands.extend(rest.child_by_field_name("right"));
                match rest.child_by_field_name("left") {
                    Some(left) if left.k() == Kind::Binary && operator(left) == own => rest = left,
                    left => {
                        operands.extend(left);
                        break;
                    }
                }
            }
            operands.reverse();
        }
        // Preserve the literal suffix for module-relative `require(prefix .. "name")`.
        let is_near = own == ".." && operands.len() == 2 && self.is_own_name(operands[0]);
        let mut result = PLAIN;
        for (index, operand) in operands.into_iter().enumerate() {
            let value = self.value(operand, purpose);
            result = match own {
                "or" if index > 0 => self.add_expr(Expr::Either {
                    one: result,
                    other: value,
                }),
                "or" | "and" | ".." => value,
                _ => PLAIN,
            };
        }
        if own == ".." {
            let (text, span) = match self.facts.exprs[result as usize] {
                Expr::Text(text) if is_near => (text, self.places.exprs[result as usize]),
                _ => (NONE, Span::default()),
            };
            return self.add_expr_at(Expr::Ending(text), span);
        }
        result
    }

    /// Method declarations add an implicit `self` parameter.
    fn function(&mut self, node: Node<'_>, is_method: bool, purpose: Purpose<'_>) -> ExprId {
        let entity = self.entity(purpose.parent, purpose.name, EntityKind::Function);
        let id = self.facts.functions.len() as FunctionId;
        let notes = purpose.notes;
        let types = notes.map_or(List::default(), |notes| notes.results);
        self.facts.functions.push(Function {
            entity,
            parameters: List::default(),
            returns: List::default(),
            owner: purpose.owner,
            types,
            takes_self: is_method,
            is_module_declaration: self.scopes.len() == 1
                && node.k() == Kind::FunctionDeclaration
                && !node.has_error(),
            has_indirect_return: false,
        });
        let value = self.add_expr(Expr::Function(id));
        let around = std::mem::replace(&mut self.around, entity);
        let function = std::mem::replace(&mut self.function, id);
        let function_scope = std::mem::replace(&mut self.function_scope, self.scopes.len());
        self.open_scope();
        let annotated = |name: Name| {
            let parameters = notes.map_or(&[][..], |notes| &notes.parameters);
            parameters
                .iter()
                .filter(move |parameter| parameter.0 == name)
        };
        let mut parameters = Vec::new();
        if is_method {
            let name = self.around_name("self");
            let ty = annotated(name).next().map_or(NONE, |parameter| parameter.2);
            parameters.push(self.declare(name, Span::default(), LocalKind::Receiver, ty));
        }
        if let Some(list) = node.child_by_field_name("parameters") {
            let unique_signature =
                !list.has_error() && notes.is_some_and(|notes| notes.overloads.is_empty());
            for part in list.parts().filter(|part| part.k() == Kind::Identifier) {
                let name = self.name_of(part);
                if !self
                    .budget
                    .spend(notes.map_or(0, |notes| notes.parameters.len()))
                {
                    break;
                }
                let is_receiver = parameters.is_empty() && self.facts.text(name) == "self";
                if is_receiver {
                    self.facts.functions[id as usize].takes_self = true;
                }
                let mut annotations = annotated(name);
                let (ty, span) = annotations
                    .next()
                    .map_or((NONE, None), |(_, span, ty)| (*ty, Some(*span)));
                let has_input_type =
                    unique_signature && span.is_some() && annotations.next().is_none();
                let kind = LocalKind::Parameter { has_input_type };
                let local = self.declare(name, part.place(), kind, ty);
                if let Some(span) = span {
                    self.places.locals.push((span, local, false));
                }
                parameters.push(local);
            }
        }
        let parameters = self.value_list(&parameters);
        self.facts.functions[id as usize].parameters = parameters;
        self.body(node);
        self.close_scope();
        self.around = around;
        self.function = function;
        self.function_scope = function_scope;
        value
    }
}
