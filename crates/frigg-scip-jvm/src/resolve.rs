//! Emits JVM declarations, references and open names for one source file.
//! A fresh parse supplies byte spans omitted from stored facts. After a partial
//! traversal, a lexical pass leaves unvisited names open rather than losing them.

use frigg_scip::{Definition, Key, Name, SymbolKind, Target, Writer};

use crate::Jvm;
use crate::ast::{
    Ast, ClassIndex, ClassKind, Flags, Language, Member, MemberIndex, MemberKind, Owner, Span,
};
use crate::code::{Coder, Sink};
use crate::lexer;
use crate::project::Question;
use crate::types::{Likely, Ty};
use crate::view::{Cache, Link, Meaning, View, World};

pub(crate) fn resolve(
    path: &str,
    text: &str,
    view: &frigg_scip::View<'_, Jvm>,
    out: &mut Writer<'_, Jvm>,
) {
    let cache = Cache::default();
    let mut said = Vec::new();
    // Skip a second parse when declaration extraction failed.
    let is_readable = view.ask(Question::File(Name::of(path))).is_some();
    let ast = is_readable
        .then(|| crate::read(path, text, view.budget()))
        .flatten();
    if ast.is_none() {
        // Exhaustion marks the file unfinished in the update summary.
        let _ = view.budget().spend(usize::MAX);
    }
    if let Some(ast) = ast
        && let Some(view) = View::new(World::Complete(view), Name::of(path), &ast.facts, &cache)
    {
        let mut says = Says {
            out,
            text,
            broken: &ast.broken,
            view: &view,
            said: &mut said,
        };
        let mut file = File {
            view: &view,
            ast: &ast,
            says: &mut says,
        };
        file.declarations();
        file.head();
        file.imports();
        file.code();
    }
    open_rest(path, text, said, out);
    if cache.is_unfinished() {
        // Open links are already emitted; report the incomplete traversal in the summary.
        let _ = view.budget().spend(usize::MAX);
    }
}

fn range(span: Span) -> std::ops::Range<usize> {
    span.start as usize..span.end as usize
}

/// Tracks emitted spans so recovery only marks unvisited names open.
struct Says<'s, 'w, 'a, 'p> {
    out: &'s mut Writer<'w, Jvm>,
    text: &'s str,
    /// See [`Ast::broken`].
    broken: &'s [Span],
    view: &'s View<'a, 'p>,
    said: &'s mut Vec<Span>,
}

impl Sink for Says<'_, '_, '_, '_> {
    fn link(&mut self, at: Span, link: Link) {
        if at.is_none() {
            return;
        }
        self.said.push(at);
        let is_broken = self.is_broken(at);
        let at = range(at);
        match link {
            // Later expressions can depend on a subtree skipped at the depth limit.
            _ if is_broken || self.view.cache.is_cut() => self.out.open(at),
            Link::Key(key) => self.out.refer(at, key),
            Link::Expected(key) => {
                self.out.refer(at.clone(), key);
                // Link the platform implementation only when the visible `actual` is unique.
                if let [actual] = &*self.view.actuals(key) {
                    self.out.refer(at, *actual);
                }
            }
            Link::Local(number) => self.out.refer(at, Target::Local(number)),
            Link::Outside => self.out.outside(at),
            Link::Nothing => {}
            Link::Open => self.out.open(at),
        }
    }

    fn candidate(&mut self, at: Span, target: Key) {
        if !at.is_none() && !self.is_broken(at) && !self.view.cache.is_cut() {
            self.out.open_candidate(at.start as usize, target);
        }
    }

    fn variable(&mut self, at: Span, number: u32, ty: Option<Key>, is_parameter: bool) {
        let kind = match is_parameter {
            true => SymbolKind::Parameter,
            false => SymbolKind::Variable,
        };
        let what = Definition {
            of_type: ty,
            ..Definition::new(self.word(at), kind)
        };
        self.said.push(at);
        self.out.define(range(at), Target::Local(number), what);
    }
}

impl<'s> Says<'s, '_, '_, '_> {
    fn is_broken(&self, at: Span) -> bool {
        let after = self.broken.partition_point(|broken| broken.end <= at.start);
        let next = self.broken.get(after);
        next.is_some_and(|broken| broken.start <= at.start)
    }

    fn word(&self, at: Span) -> &'s str {
        self.text.get(range(at)).unwrap_or_default()
    }

    fn define(&mut self, at: Span, key: Key, what: Definition<'_>) {
        if !at.is_none() {
            self.said.push(at);
            self.out.define(range(at), key, what);
        }
    }
}

/// Leave unvisited names open after parse or resolution failures.
fn open_rest(path: &str, text: &str, mut said: Vec<Span>, out: &mut Writer<'_, Jvm>) {
    said.sort_unstable();
    let mut said = said.iter().peekable();
    let words = match path.ends_with(".java") {
        true => lexer::java_words(text),
        false => lexer::kotlin_words(text),
    };
    for word in words {
        while said.next_if(|said| said.start < word.start).is_some() {}
        if said.peek().is_none_or(|said| said.start != word.start) {
            out.open(range(word));
        }
    }
}

struct File<'f, 'a, 'p, 's, 'w> {
    view: &'f View<'a, 'p>,
    ast: &'a Ast,
    says: &'f mut Says<'s, 'w, 'a, 'p>,
}

impl File<'_, '_, '_, '_, '_> {
    /// Local variables are emitted separately during expression analysis.
    fn declarations(&mut self) {
        let facts = &self.ast.facts;
        for (index, class) in facts.classes.iter().enumerate() {
            let key = self.view.keys.classes[index];
            if class.name.span.is_none() || !self.view.spend(4) {
                continue;
            }
            let kind = match class.kind {
                // Use the source declaration kind: Kotlin `annotation class`, Java `@interface`.
                ClassKind::Annotation if facts.language == Language::Kotlin => SymbolKind::Class,
                ClassKind::Interface | ClassKind::Annotation => SymbolKind::Interface,
                ClassKind::Enum => SymbolKind::Enum,
                ClassKind::Object => SymbolKind::Object,
                _ => SymbolKind::Class,
            };
            let above = self.view.above(key);
            let above = above.classes.iter().skip(1).map(|(class, _)| *class);
            let implements = above.filter(|class| {
                !self.view.is_std(*class) && self.view.is_here(*class) == Likely::Yes
            });
            let expected = self.view.expected(key, self.view.flags_of(key));
            let implements = expected.into_iter().chain(implements);
            let what = Definition {
                implements: &implements.collect::<Vec<_>>(),
                ..Definition::new(self.says.word(class.name.span), kind)
            };
            self.says.define(class.name.span, key, what);
            for (own, parameter) in self.parameters_of(key).iter().zip(&class.parameters) {
                self.type_parameter(*own, parameter.name.span);
            }
        }
        for (index, member) in facts.members.iter().enumerate() {
            if self.view.spend(4) {
                self.member(MemberIndex(index as u32), member);
            }
        }
    }

    fn parameters_of(&self, class: Key) -> Vec<Key> {
        let parameters = self
            .view
            .info(class)
            .map_or(&[][..], |info| &info.parameters);
        parameters.iter().map(|own| own.key).collect()
    }

    fn type_parameter(&mut self, key: Key, at: Span) {
        let what = Definition::new(self.says.word(at), SymbolKind::TypeParameter);
        self.says.define(at, key, what);
    }

    fn member(&mut self, index: MemberIndex, member: &Member) {
        let key = self.view.keys.members[index.at()];
        let Some((info, types)) = self.view.member(key) else {
            return;
        };
        let class = match member.owner {
            Owner::Class(class) => Some(class),
            _ => None,
        };
        let is_static = member.flags.has(Flags::STATIC);
        let kind = match member.kind {
            MemberKind::Initializer => return,
            MemberKind::Method if info.is_top || class.is_none() => SymbolKind::Function,
            MemberKind::Method if is_static => SymbolKind::StaticMethod,
            MemberKind::Method => SymbolKind::Method,
            MemberKind::Constructor => SymbolKind::Constructor,
            MemberKind::Field if is_static => SymbolKind::StaticVariable,
            MemberKind::Field => SymbolKind::Field,
            MemberKind::Property => SymbolKind::Property,
            MemberKind::EnumConstant => SymbolKind::EnumMember,
            MemberKind::Alias => SymbolKind::TypeAlias,
        };
        let is_value = matches!(
            member.kind,
            MemberKind::Field | MemberKind::Property | MemberKind::EnumConstant
        );
        let mut at = member.name.span;
        let mut name = &*member.name.text;
        if let (MemberKind::Constructor, Some(class)) = (member.kind, class) {
            let class = &self.ast.facts.classes[class.at()].name;
            name = &class.text;
            if at.is_none() {
                at = class.span;
            }
        }
        let implements = class.map(|class| self.view.keys.classes[class.at()]);
        let implements = implements.map(|class| self.view.overridden(class, key));
        let expected = self.view.expected(key, info.flags).into_iter();
        let implements = expected.chain(implements.into_iter().flatten());
        let implements = implements.collect::<Vec<_>>();
        let of_type = match is_value {
            true => self.view.declared_class(&self.view.type_of(key)),
            false => None,
        };
        let what = Definition {
            name,
            kind,
            implements: &implements,
            of_type,
        };
        self.says.define(at, key, what);
        for (own, parameter) in info.parameters.iter().zip(&member.more().parameters) {
            self.type_parameter(own.key, parameter.name.span);
        }
        for (number, (own, value)) in info.values.iter().zip(&member.values).enumerate() {
            // Constructor properties share their parameter's span and own its references.
            if own.property.is_none() {
                let ty = types.and_then(|types| types.values.get(number));
                let what = Definition {
                    of_type: ty.and_then(|ty| self.view.declared_class(ty)),
                    ..Definition::new(self.says.word(value.name.span), SymbolKind::Parameter)
                };
                self.says.define(value.name.span, own.key, what);
            }
        }
    }

    fn head(&mut self) {
        let facts = &self.ast.facts;
        for index in 0..facts.classes.len() {
            // In `a.new B() { .. }`, only expression lookup has the receiver needed
            // to resolve `B`. Don't emit a competing fallback from the class header.
            let is_said = facts.language == Language::Java
                && facts.classes[index].kind == ClassKind::Anonymous;
            let mut emit = |at: Span, link: Link| {
                if !is_said || !matches!(link, Link::Outside | Link::Open) {
                    self.says.link(at, link);
                }
            };
            self.view
                .resolve_header(ClassIndex(index as u32), &mut emit);
            self.view.cache.mend();
        }
        for index in 0..facts.members.len() {
            let mut emit = |at: Span, link: Link| self.says.link(at, link);
            self.view
                .resolve_signature(MemberIndex(index as u32), &mut emit);
            self.view.cache.mend();
        }
    }

    fn imports(&mut self) {
        let facts = &self.ast.facts;
        for word in &facts.package {
            self.says.link(word.span, Link::Nothing);
        }
        for index in 0..facts.imports.len() {
            self.import(index);
        }
    }

    /// One import can refer to several overloads.
    fn import(&mut self, index: usize) {
        let import = &self.ast.facts.imports[index];
        if import.path.is_empty() {
            return;
        }
        let view = self.view;
        let names = view.import_path(index);
        let found = view.class_at_path(&names);
        let used = found.as_ref().map_or(0, |(_, used)| *used);
        let places = &self.ast.imports[index];
        let spans = &*places.path;
        let mut last = Vec::new();
        if let Some((class, used)) = &found {
            let mut emit = |at: Span, link: Link| self.says.link(at, link);
            view.emit_classes(class, &names[..*used], &spans[..*used], &mut emit);
            if *used == names.len() {
                last.push(view.link(class));
            }
        }
        let is_kotlin = self.ast.facts.language == Language::Kotlin;
        if let (Some((name, before)), false) = (names.split_last(), import.is_star) {
            let mut members = Vec::new();
            if used == before.len()
                && let Some((Meaning::Class(class), _)) = &found
            {
                let class = Ty::Class(*class, view.own_args(*class));
                let all = view.members(&class, *name);
                members.extend(all.found.iter().map(|found| found.key));
                if members.is_empty() {
                    let is_open = all.is_open && view.declares(*name);
                    last.push(match is_open {
                        true => Link::Open,
                        false => Link::Outside,
                    });
                }
            }
            if let Some((Meaning::Open, _)) = &found
                && view.declares(*name)
            {
                last.push(Link::Open);
            }
            if is_kotlin && (used == 0 || used == names.len()) {
                let functions = view.functions_in(&before.into(), *name);
                members.extend(functions.all());
                if functions.is_open && members.is_empty() && last.is_empty() {
                    last.push(Link::Open);
                }
            }
            last.extend(members.iter().map(|key| view.link_to_member(*key)));
            if last.is_empty() && used == 0 && view.imports_own(index) {
                // A missing project import may refer to generated code.
                last.push(Link::Open);
            }
        }
        let end = spans.len() - usize::from(!last.is_empty() || used == names.len());
        match &found {
            None => {
                for (span, link) in spans.iter().zip(view.package_links(&names[..end])) {
                    self.says.link(*span, link);
                }
            }
            Some((found, _)) => {
                let link = match view.link(found) {
                    Link::Outside => Link::Outside,
                    _ => Link::Open,
                };
                for span in &spans[used.min(end)..end] {
                    self.says.link(*span, link);
                }
            }
        }
        let at = spans.last().copied().filter(|_| used < names.len());
        for span in at.into_iter().chain(places.alias) {
            let is_known = last.iter().any(Link::is_known);
            for link in &last {
                if !is_known || link.is_known() {
                    self.says.link(span, *link);
                }
            }
        }
        if used == names.len() {
            // The class link is already emitted; include same-named functions as well.
            for link in last.iter().skip(1) {
                if let (true, Some(span)) = (link.is_known(), spans.last()) {
                    self.says.link(*span, *link);
                }
            }
        }
    }

    fn code(&mut self) {
        let ast = self.ast;
        let mut coder = Coder::new(self.view, &ast.facts, &ast.bodies, self.says);
        coder.file();
        for annotation in &ast.annotations {
            coder.annotation(annotation);
        }
    }
}
