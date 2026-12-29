//! Fills an [`Ast`]. The readers of both languages use it.

use frigg_scip::{Budget, Name};

use crate::ast::{
    Annotation, Argument, Ast, Class, ClassIndex, ClassKind, Code, Exit, Expr, ExprId, Facts,
    Flags, Ident, Import, ImportSpans, Language, MAX_PARAMETERS, MAX_PATH, MAX_TYPE_PARAMETERS,
    Member, MemberIndex, Owner, Span, TypeId, TypeRef,
};

/// The steps that a declaration costs. Those of real code have so much text that a file has ten
/// times more.
pub(crate) const DECLARATION: usize = 500;

/// What was around before [`Builder::enter`].
#[derive(Debug)]
pub(crate) struct Around {
    owner: Owner,
    previous: Option<ClassIndex>,
}

/// The loops and other statements around some code that a `break` can leave.
#[derive(Debug, Default)]
pub(crate) struct Breaks<'s>(Vec<Breakable<'s>>);

#[derive(Debug)]
struct Breakable<'s> {
    label: Option<&'s str>,
    /// Whether it needs no label.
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

    /// Returns whether a `break` leaves the last one.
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
    /// The member whose code this is in. Of members inside of others it is the outermost one.
    pub(crate) code_of: Option<MemberIndex>,
    /// How often something could not be read.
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

    /// Notes that the file is not read if a path has too many names.
    pub(crate) fn check_path(&mut self, count: usize) {
        self.ast.is_cut |= count > MAX_PATH;
    }

    /// The same for lists of values, bounds and supertypes.
    pub(crate) fn check_list(&mut self, count: usize) {
        self.ast.is_cut |= count > MAX_PARAMETERS;
    }

    /// The same for type parameters.
    pub(crate) fn check_parameters(&mut self, count: usize) {
        self.ast.is_cut |= count > MAX_TYPE_PARAMETERS;
    }

    /// Counts memory that stays in use. It costs more than work, because a budget that is enough
    /// for the work would be far too much memory. A spent budget is noticed at the end.
    pub(crate) fn hold<T>(&self) {
        let _ = self.budget.spend(size_of::<T>() / 2);
    }

    /// A declaration has an entry in the project, a symbol and more.
    fn hold_declaration(&self) {
        let _ = self.budget.spend(DECLARATION);
    }

    /// Notes that something could not be read here. What that makes unknown depends on where it is.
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

    /// Goes into the code of a member. [`Self::leave_code`] gets the result back.
    pub(crate) fn enter_code(&mut self, member: MemberIndex) -> Option<MemberIndex> {
        let around = self.code_of;
        self.code_of = around.or(Some(member));
        around
    }

    /// `span` is all of the code.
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

    /// Where expressions and types go now.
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

    /// Adds a class to what is around it. What it declares is added after [`Self::enter`].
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

    /// Adds a member to the class around it, or a function to the code around it.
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

    /// Goes into a class or member. [`Self::leave`] gets the result back.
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
