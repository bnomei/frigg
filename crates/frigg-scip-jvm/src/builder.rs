//! Shared AST construction, scope tracking and error recovery for Java and Kotlin.
//! Oversized declaration lists invalidate the file rather than dropping parameters
//! or supertypes that could change overload selection in another file.

use frigg_scip::{Budget, Name};

use crate::ast::{
    Annotation, Argument, Ast, Class, ClassIndex, ClassKind, Code, Exit, Expr, ExprId, Facts,
    Flags, Ident, Import, ImportSpans, Language, MAX_PARAMETERS, MAX_PATH, MAX_TYPE_PARAMETERS,
    Member, MemberIndex, Owner, Span, TypeId, TypeRef,
};

/// Budget charge per declaration.
pub(crate) const DECLARATION: usize = 500;

/// Scope saved by [`Builder::enter`].
#[derive(Debug)]
pub(crate) struct Around {
    owner: Owner,
    previous: Option<ClassIndex>,
}

/// Enclosing statements that can be targets of `break`.
#[derive(Debug, Default)]
pub(crate) struct Breaks<'s>(Vec<Breakable<'s>>);

#[derive(Debug)]
struct Breakable<'s> {
    label: Option<&'s str>,
    /// Eligible target for an unlabeled `break`.
    is_near: bool,
    is_left: bool,
}

impl<'s> Breaks<'s> {
    pub(crate) fn enter(&mut self, label: Option<&'s str>, is_near: bool) {
        self.0.push(Breakable {
            label,
            is_near,
            is_left: false,
        });
    }

    /// Pop the innermost statement and report whether a `break` targets it.
    pub(crate) fn leave(&mut self) -> bool {
        self.0.pop().is_some_and(|last| last.is_left)
    }

    pub(crate) fn leave_loop(&mut self, is_endless: bool) -> Exit {
        match self.leave() {
            true => Exit::Break,
            false if is_endless => Exit::Never,
            false => Exit::Condition,
        }
    }

    pub(crate) fn jump(&mut self, label: Option<&str>) {
        let mut around = self.0.iter_mut().rev();
        let target = around.find(|around| match label {
            Some(_) => around.label == label,
            None => around.is_near,
        });
        if let Some(target) = target {
            target.is_left = true;
        }
    }
}

#[derive(Debug)]
pub(crate) struct Builder<'b> {
    pub ast: Ast,
    pub budget: &'b Budget,
    /// Whether expressions and types go to [`Facts::code`].
    pub is_fact: bool,
    pub owner: Owner,
    /// The last local class whose name is known here.
    pub previous: Option<ClassIndex>,
    /// Outermost member body containing the current code.
    pub(crate) code_of: Option<MemberIndex>,
    /// Parse error count, independent of the number of affected declarations.
    pub(crate) breaks: u32,
}

impl<'b> Builder<'b> {
    pub(crate) fn new(language: Language, budget: &'b Budget) -> Self {
        Self {
            ast: Ast {
                facts: Facts {
                    language,
                    ..Facts::default()
                },
                ..Ast::default()
            },
            budget,
            is_fact: false,
            owner: Owner::File,
            previous: None,
            code_of: None,
            breaks: 0,
        }
    }

    pub(crate) fn check_path(&mut self, count: usize) {
        self.ast.is_cut |= count > MAX_PATH;
    }

    /// Value parameters, bounds and supertypes share a limit.
    pub(crate) fn check_list(&mut self, count: usize) {
        self.ast.is_cut |= count > MAX_PARAMETERS;
    }

    pub(crate) fn check_parameters(&mut self, count: usize) {
        self.ast.is_cut |= count > MAX_TYPE_PARAMETERS;
    }

    /// Charge retained memory without skipping the insertion: later IDs depend on it.
    pub(crate) fn hold<T>(&self) {
        let _ = self.budget.spend(size_of::<T>() / 2);
    }

    /// Include the project entry and symbol in the declaration charge.
    fn hold_declaration(&self) {
        let _ = self.budget.spend(DECLARATION);
    }

    /// Invalidate the enclosing body, class or file according to the error's scope.
    pub(crate) fn broken(&mut self) {
        self.breaks += 1;
        let mut owner = self.owner;
        if let Some(member) = self.code_of {
            return self.flag(member, Flags::BROKEN);
        }
        if let Owner::Member(member) = owner {
            owner = self.ast.facts.members[member.at()].owner;
        }
        match owner {
            Owner::Class(class) if self.class_mut(class).kind != ClassKind::File => {
                self.class_mut(class).flags.add(Flags::BROKEN);
            }
            _ => self.ast.is_cut = true,
        }
    }

    /// Preserve the outermost member for error recovery. Pass the result to [`Self::leave_code`].
    pub(crate) fn enter_code(&mut self, member: MemberIndex) -> Option<MemberIndex> {
        let around = self.code_of;
        self.code_of = around.or(Some(member));
        around
    }

    /// `span` must cover the entire member body.
    pub(crate) fn leave_code(
        &mut self,
        member: MemberIndex,
        around: Option<MemberIndex>,
        span: Span,
    ) {
        self.code_of = around;
        if around.is_none() && self.member_mut(member).flags.has(Flags::BROKEN) {
            self.lose(span);
        }
    }

    /// Leaves all names in a part of the text open.
    pub(crate) fn lose(&mut self, span: Span) {
        let broken = &mut self.ast.broken;
        while broken.last().is_some_and(|last| last.start >= span.start) {
            broken.pop();
        }
        broken.push(span);
    }

    pub(crate) fn ident(&self, name: &str, span: Span) -> Ident {
        Ident {
            name: Name::of(name),
            span,
        }
    }

    pub(crate) fn code(&mut self) -> &mut Code {
        match self.is_fact {
            true => &mut self.ast.facts.code,
            false => &mut self.ast.bodies,
        }
    }

    pub(crate) fn expr(&mut self, expr: Expr) -> ExprId {
        self.hold::<Expr>();
        let code = self.code();
        code.exprs.push(expr);
        ExprId(code.exprs.len() as u32 - 1)
    }

    pub(crate) fn ty(&mut self, ty: TypeRef) -> TypeId {
        self.hold::<TypeRef>();
        let code = self.code();
        code.types.push(ty);
        TypeId(code.types.len() as u32 - 1)
    }

    /// Register the class before entering its scope to add nested declarations.
    pub(crate) fn class(&mut self, class: Class) -> ClassIndex {
        self.hold_declaration();
        let index = ClassIndex(self.ast.facts.classes.len() as u32);
        if let Owner::Class(owner) = self.owner {
            self.ast.facts.classes[owner.at()].classes.push(index);
        }
        self.ast.facts.classes.push(Class {
            owner: self.owner,
            previous: self.previous,
            ..class
        });
        index
    }

    pub(crate) fn member(&mut self, member: Member) -> MemberIndex {
        self.hold_declaration();
        let index = MemberIndex(self.ast.facts.members.len() as u32);
        if let Owner::Class(owner) = self.owner {
            self.ast.facts.classes[owner.at()].members.push(index);
        }
        let mut member = Member {
            owner: self.owner,
            ..member
        };
        member.with_more(|more| more.previous = self.previous);
        self.ast.facts.members.push(member);
        index
    }

    /// Adds an import. A `*` is not a part of its path.
    pub(crate) fn import(
        &mut self,
        path: &[Ident],
        alias: Option<Ident>,
        is_star: bool,
        is_static: bool,
        text: &str,
    ) {
        let is_class = |name: &Ident| {
            let word = text.get(name.span.start as usize..).unwrap_or_default();
            word.starts_with(char::is_uppercase)
        };
        let last = path.len().saturating_sub(1);
        let packages = path.iter().position(is_class).unwrap_or(last).min(last);
        self.ast.facts.imports.push(Import {
            path: path.iter().map(|name| name.name).collect(),
            alias: alias.map(|name| name.name),
            is_star,
            is_static,
            packages: packages as u8,
        });
        self.ast.imports.push(ImportSpans {
            path: path.iter().map(|name| name.span).collect(),
            alias: alias.map(|name| name.span),
        });
    }

    pub(crate) fn annotation(&mut self, owner: Owner, ty: TypeId, arguments: Box<[Argument]>) {
        self.hold::<Annotation>();
        self.ast.annotations.push(Annotation {
            owner,
            ty,
            arguments,
        });
    }

    /// Save the enclosing scope for [`Self::leave`].
    pub(crate) fn enter(&mut self, owner: Owner) -> Around {
        let around = Around {
            owner: self.owner,
            previous: self.previous,
        };
        // The names of local classes around a class are found through it.
        if matches!(owner, Owner::Class(_)) {
            self.previous = None;
        }
        self.owner = owner;
        around
    }

    pub(crate) fn leave(&mut self, around: Around) {
        self.owner = around.owner;
        self.previous = around.previous;
    }

    pub(crate) fn class_mut(&mut self, index: ClassIndex) -> &mut Class {
        &mut self.ast.facts.classes[index.at()]
    }

    pub(crate) fn member_mut(&mut self, index: MemberIndex) -> &mut Member {
        &mut self.ast.facts.members[index.at()]
    }

    pub(crate) fn flag(&mut self, index: MemberIndex, flag: Flags) {
        self.member_mut(index).flags.add(flag);
    }
}
