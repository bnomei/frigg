//! Goes through the statements of functions.

use std::mem::{replace, take};

use frigg_scip::SymbolKind;

use crate::ast::{
    After, Block, Clause, Decl, DeclData, Expr, First, If, Range, Stmt, TypeSwitch, each,
};
use crate::names::Name;
use crate::resolver::{LocalType, Resolver, Target};
use crate::scope::Entity;
use crate::types::{Form, Ty, Tys};

impl<'a> Resolver<'a, '_> {
    /// Goes through the body of a function whose parameters are declared in the current scope.
    pub(crate) fn function_body(&mut self, body: &'a Block) {
        let labels = take(&mut self.labels);
        let jumps = take(&mut self.jumps);
        self.stmts(body);
        // A jump can come before its label.
        for ident in replace(&mut self.jumps, jumps) {
            let target = self.labels.get(&ident.name).copied();
            self.link(ident, target.unwrap_or(Target::Open));
        }
        self.labels = labels;
    }

    fn block(&mut self, block: &'a Block) {
        self.env.scope.enter();
        self.stmts(block);
        self.env.scope.leave();
    }

    fn stmts(&mut self, block: &'a Block) {
        for name in &block.skipped {
            self.env.scope.declare(*name, Entity::Unclear);
        }
        let mut value = None;
        for stmt in &block.stmts {
            if let Stmt::Decl(decl) = stmt {
                // A constant can have the type and value of one before it.
                match &decl.data {
                    DeclData::Const { repeats: true, .. } => {
                        self.repeated_const(decl, value);
                        continue;
                    }
                    DeclData::Const { .. } => value = Some(&**decl),
                    _ => {}
                }
            }
            self.stmt(stmt);
        }
    }

    fn all(&mut self, exprs: &'a [Expr]) {
        for expr in exprs {
            self.expr(expr);
        }
    }

    fn optional(&mut self, stmt: Option<&'a Stmt>) {
        if let Some(stmt) = stmt {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &'a Stmt) {
        self.nested((), |this| match stmt {
            Stmt::Expr(expr) => _ = this.expr(expr),
            Stmt::Send { channel, value } => {
                this.expr(channel);
                this.expr(value);
            }
            Stmt::Assign { left, right } => {
                if right.is_empty() {
                    let names = left.iter().filter_map(Expr::as_ident);
                    names.for_each(|ident| this.leave_open(ident.name));
                }
                this.all(left);
                this.all(right);
            }
            Stmt::Define { left, right } => this.define_variables(left, right),
            Stmt::Decl(decl) => this.local_decl(decl),
            Stmt::Return(values) => this.all(values),
            Stmt::Label(ident) => {
                let target = this.define_local(*ident, SymbolKind::Variable, None);
                let entry = this.labels.entry(ident.name);
                entry
                    .and_modify(|other| *other = Target::Open)
                    .or_insert(target);
            }
            Stmt::Jump(ident) => this.jumps.push(*ident),
            Stmt::Block(block) => this.block(block),
            Stmt::If(stmt) => this.if_stmt(stmt),
            Stmt::Switch(stmt) => {
                this.env.scope.enter();
                this.optional(stmt.init.as_ref());
                this.optional(stmt.tag.as_ref());
                this.clauses(&stmt.clauses);
                this.env.scope.leave();
            }
            Stmt::TypeSwitch(stmt) => this.type_switch(stmt),
            Stmt::Select(clauses) => this.clauses(clauses),
            Stmt::For(stmt) => {
                this.env.scope.enter();
                this.optional(stmt.init.as_ref());
                this.optional(stmt.condition.as_ref());
                this.optional(stmt.post.as_ref());
                this.block(&stmt.body);
                this.env.scope.leave();
            }
            Stmt::Range(stmt) => this.range(stmt),
            Stmt::Unclear(names) => names.iter().for_each(|name| this.leave_open(*name)),
            Stmt::Lost(names) => names.iter().for_each(|name| this.env.scope.lose(*name)),
        });
    }

    /// Somebody can be about to declare a name here. If the block already has it, that does not
    /// change what it means.
    fn leave_open(&mut self, name: Name) {
        if !self.env.scope.has_here(name) {
            self.env.scope.declare(name, Entity::Unclear);
        }
    }

    /// Declares what is on the left of `:=`, except for what the block already has.
    fn declare_variables(&mut self, left: &'a [Expr], types: &[Ty]) {
        let idents = left.iter().filter_map(Expr::as_ident);
        let mut idents = idents.filter(|ident| !ident.name.is_blank());
        let count = idents.clone().count();
        // There has to be a new one. Otherwise the block declares all of them twice.
        if count > 0 && idents.all(|ident| self.env.scope.has_here(ident.name)) {
            for ident in left.iter().filter_map(Expr::as_ident) {
                self.env.scope.declare(ident.name, Entity::Unclear);
            }
            return self.all(left);
        }
        for (number, expr) in left.iter().enumerate() {
            let Some(ident) = expr.as_ident() else {
                self.expr(expr);
                // The `.` can belong to a line before this one that is not finished.
                if let Some(After::Selector(ident)) = expr.after.last() {
                    self.leave_open(ident.name);
                }
                continue;
            };
            // If it is not certain that the block already has it, one alone still has to be new.
            let scope = &self.env.scope;
            if scope.has_here(ident.name) || count > 1 && scope.is_unclear_here(ident.name) {
                self.name(ident, false);
                continue;
            }
            let ty = types.get(number).copied().unwrap_or(Ty::UNKNOWN);
            self.declare_local(ident, SymbolKind::Variable, ty.of_variable());
        }
    }

    /// The types of values for so many names.
    fn types_of(&mut self, values: &'a [Expr], count: usize) -> Vec<Ty> {
        match values {
            [value] if count > 1 => self.several(value, count),
            _ => values.iter().map(|value| self.value(value)).collect(),
        }
    }

    fn define_variables(&mut self, left: &'a [Expr], right: &'a [Expr]) {
        let types = self.types_of(right, left.len());
        self.declare_variables(left, &types);
    }

    fn if_stmt(&mut self, stmt: &'a If) {
        // What an `if` declares can also be used in everything after its `else`.
        for arm in &stmt.arms {
            self.env.scope.enter();
            self.optional(arm.init.as_ref());
            self.optional(arm.condition.as_ref());
            self.block(&arm.then);
        }
        if let Some(other) = &stmt.other {
            self.block(other);
        }
        for _ in &stmt.arms {
            self.env.scope.leave();
        }
    }

    fn clauses(&mut self, clauses: &'a [Clause]) {
        for clause in clauses {
            self.env.scope.enter();
            self.all(&clause.values);
            self.optional(clause.communication.as_ref());
            self.stmts(&clause.body);
            self.env.scope.leave();
        }
    }

    fn type_switch(&mut self, stmt: &'a TypeSwitch) {
        self.env.scope.enter();
        self.optional(stmt.init.as_ref());
        let value = self.value(&stmt.value);
        let target = stmt.bound.map(|ident| {
            let target = self.define_local(ident, SymbolKind::Variable, None);
            (ident.name, target)
        });
        for clause in &stmt.clauses {
            self.env.scope.enter();
            let mut ty = value;
            for expr in &clause.values {
                let found = self.expr(expr);
                // With a single type, the variable has that.
                if clause.values.len() == 1 && self.as_value(found) != Ty::NIL {
                    ty = self.as_type(found);
                }
            }
            if let Some((name, target)) = target {
                let entity = Entity::Value { target, ty };
                self.env.scope.declare(name, entity);
            }
            self.stmts(&clause.body);
            self.env.scope.leave();
        }
        self.env.scope.leave();
    }

    fn range(&mut self, stmt: &'a Range) {
        let over = self.value(&stmt.over);
        self.env.scope.enter();
        if stmt.is_define {
            let (key, value) = self.range_types(over);
            self.declare_variables(&stmt.left, &[key, value]);
        } else {
            self.all(&stmt.left);
        }
        self.block(&stmt.body);
        self.env.scope.leave();
    }

    // Declarations in functions

    fn local_decl(&mut self, decl: &'a Decl) {
        match &decl.data {
            DeclData::Function { .. } => {}
            DeclData::Var { ty, values } | DeclData::Const { ty, values, .. } => {
                let own = ty.as_ref().map(|ty| self.ty(ty));
                let types = self.types_of(values, decl.names.len());
                let is_const = matches!(decl.data, DeclData::Const { .. });
                self.declare_all(decl, own, &types, is_const);
            }
            DeclData::Type { .. } => self.local_type(decl),
        }
    }

    fn declare_all(&mut self, decl: &'a Decl, own: Option<Ty>, types: &[Ty], is_const: bool) {
        for (number, name) in decl.names.iter().enumerate() {
            let ty = own.or(types.get(number).copied()).unwrap_or(Ty::UNKNOWN);
            let (kind, ty) = match is_const {
                true => (SymbolKind::Constant, ty),
                false => (SymbolKind::Variable, ty.of_variable()),
            };
            self.declare_local(name.ident, kind, ty);
        }
    }

    /// Declares a constant without a value, which has the one of `source`.
    fn repeated_const(&mut self, decl: &'a Decl, source: Option<&'a Decl>) {
        let (mut own, mut types) = (None, Vec::new());
        if let Some(DeclData::Const { ty, values, .. }) = source.map(|source| &source.data) {
            // The names in it already have their links.
            let is_recording = replace(&mut self.env.is_recording, false);
            match ty {
                Some(ty) => own = Some(self.ty(ty)),
                None => types.extend(values.iter().map(|value| self.const_type(value))),
            }
            self.env.is_recording = is_recording;
        }
        self.declare_all(decl, own, &types, true);
    }

    fn local_type(&mut self, decl: &'a Decl) {
        let (
            [name],
            DeclData::Type {
                params,
                ty,
                is_alias,
            },
        ) = (&decl.names[..], &decl.data)
        else {
            return;
        };
        let kind = match (is_alias, &ty.inner().first) {
            (true, _) => SymbolKind::TypeAlias,
            (_, First::Struct(_)) => SymbolKind::Struct,
            (_, First::Interface(_)) => SymbolKind::Interface,
            _ => SymbolKind::Class,
        };
        let target = self.define_local(name.ident, kind, None);
        let count = each(params).count();
        let owner = (count > 0).then(|| self.add_local_owner(count));
        let own = owner.map_or(Tys::NONE, |owner| self.owner(owner).params);
        let number = self.local_types.len();
        let named = match is_alias {
            true => Ty::UNKNOWN,
            false => {
                self.local_types.push(LocalType {
                    ty: Ty::UNKNOWN,
                    params: own,
                });
                self.make(Form::Local(number as u32, own))
            }
        };
        let entity = Entity::Type {
            target,
            ty: named,
            generic: owner,
        };
        // It already has this meaning in its own type.
        self.env.scope.declare(name.ident.name, entity);

        self.env.scope.enter();
        let around = self.env.params;
        if let Some(owner) = owner {
            let types = self.types.list(own).to_vec();
            for ((ident, _), ty) in each(params).zip(&types) {
                let target = self.define_local(ident, SymbolKind::TypeParameter, None);
                let entity = Entity::Type {
                    target,
                    ty: *ty,
                    generic: None,
                };
                self.env.scope.declare(ident.name, entity);
            }
            let mut all = self.types.list(around).to_vec();
            all.extend(types);
            self.env.params = self.list(&all);
            self.constraints(owner, params);
        }
        let ty = self.ty(ty);
        self.env.params = around;
        self.env.scope.leave();
        match is_alias {
            // Go has no aliases with type parameters in functions.
            true if owner.is_some() => {}
            true => self.env.scope.settle(name.ident.name, ty),
            false => self.local_types[number].ty = ty,
        }
    }
}
