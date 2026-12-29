//! Members of types: which declarations `value.name` means, and what type that has.

use std::rc::Rc;
use std::sync::LazyLock;

use frigg_scip::Name;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::checker::{At, Checker, Meant, Sym, Table};
use crate::infer::MAX_PARTS;
use crate::ir::{Decl, DeclKind, Keyword, Meaning, NONE, Type, WORDS, flags, some};
use crate::memo::Memo;
use crate::types::{Data, Env, Ty};

/// The answer to what a name means behind a value.
#[derive(Debug, Clone)]
pub(crate) enum Lookup {
    /// There is no such member.
    No,
    /// It could not be found out.
    Unknown,
    Outside,
    Found(Rc<Member>),
}

#[derive(Debug)]
pub(crate) struct Member {
    /// Empty if it comes from an index signature or something else without a name.
    pub decls: Vec<(At, Env)>,
    ty: Source,
    pub is_optional: bool,
    /// Code that nobody knows could declare it too.
    pub is_open: bool,
    /// How many members are inside of each other.
    depth: u32,
}

impl Member {
    /// Whether its type is the one of its declarations.
    pub(crate) fn is_declared(&self) -> bool {
        matches!(self.ty, Source::Decls)
    }
}

/// Members of types that are made of others consist of members themselves. Dropping them goes as
/// deep as they do.
const MAX_MEMBER_DEPTH: u32 = 200;

/// Of the classes and interfaces that one extends, not more than this are listed.
const MAX_ANCESTORS: usize = 256;

/// If a name can mean more declarations than this, nobody wants to see them.
const MAX_DECLS: usize = 256;

#[derive(Debug)]
enum Source {
    /// The type of the declarations.
    Decls,
    Known(Ty),
    /// The same member of several types.
    Union(Vec<Rc<Member>>),
    Choice(Vec<Rc<Member>>),
    Intersection(Vec<Rc<Member>>),
}

/// The members of a class, an interface or an object, by name.
#[derive(Debug, Default)]
pub(crate) struct Shape {
    pub instance: Table,
    pub statics: Table,
    pub calls: Vec<At>,
    pub constructs: Vec<At>,
    pub constructors: Vec<At>,
    pub indexes: Vec<At>,
    /// Something is spread into it, or it has names that nobody knows.
    pub spreads: Vec<At>,
    pub has_computed: bool,
    /// Some of its members are in a gap.
    pub is_broken: bool,
    /// All names in the order of the code.
    pub order: Vec<Name>,
}

/// Names that are numbers. Code hardly names members with greater ones.
static DIGITS: LazyLock<FxHashMap<Name, usize>> = LazyLock::new(|| {
    let digits = 0..MAX_PARTS;
    digits
        .map(|digits| (Name::of(&digits.to_string()), digits))
        .collect()
});

/// What a member without a declaration is looked up with.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Index {
    Name(Name),
    Number,
    Text,
    Symbol,
    /// A number or a text.
    Either,
}

/// More names than a type of people has.
const MAX_NAMES: usize = 2_000;

#[derive(Debug, Default)]
pub(crate) struct MemberCache {
    /// What a name means behind a type. The last one is what `this` is there.
    lookups: Memo<(Ty, Name, Ty), Lookup>,
    shapes: FxHashMap<At, Rc<Shape>>,
    symbol_shapes: FxHashMap<Sym, Rc<Shape>>,
    bases: Memo<Sym, Rc<[Ty]>>,
    ancestors: FxHashMap<Sym, Rc<[Sym]>>,
    names: Memo<Ty, Option<Rc<[Name]>>>,
}

impl Checker<'_, '_> {
    // Shapes.

    fn add_members(&self, at: At, shape: &mut Shape) {
        let decl = self.decl(at);
        if !self.types.keep(decl.members.len() * 48 + 16) {
            return;
        }
        if decl.has(flags::BROKEN) {
            shape.is_broken = true;
            shape.has_computed = true;
        }
        for member in &decl.members {
            let member = at.to(*member);
            let own = self.decl(member);
            match own.kind {
                DeclKind::CallSignature => shape.calls.push(member),
                DeclKind::ConstructSignature => shape.constructs.push(member),
                DeclKind::Constructor => shape.constructors.push(member),
                DeclKind::IndexSignature => shape.indexes.push(member),
                DeclKind::Spread => shape.spreads.push(member),
                _ if own.has(flags::NAMED) => {
                    let table = match own.has(flags::STATIC) {
                        true => &mut shape.statics,
                        false => &mut shape.instance,
                    };
                    let all = table.entry(own.name).or_default();
                    if all.is_empty() && !own.has(flags::STATIC) {
                        shape.order.push(own.name);
                    }
                    all.push(member);
                }
                _ => shape.has_computed |= own.has(flags::COMPUTED),
            }
        }
    }

    /// The members of an object type or an object.
    pub(crate) fn shape(&mut self, at: At) -> Rc<Shape> {
        if let Some(shape) = self.members.shapes.get(&at) {
            return Rc::clone(shape);
        }
        let mut shape = Shape::default();
        self.add_members(at, &mut shape);
        let shape = Rc::new(shape);
        self.members.shapes.insert(at, Rc::clone(&shape));
        shape
    }

    /// The members of a class or an interface, without those that it inherits.
    pub(crate) fn symbol_shape(&mut self, sym: Sym) -> Rc<Shape> {
        if let Some(shape) = self.members.symbol_shapes.get(&sym) {
            return Rc::clone(shape);
        }
        let mut shape = Shape::default();
        for at in self.decls(sym).iter() {
            if matches!(self.decl(*at).kind, DeclKind::Class | DeclKind::Interface) {
                self.add_members(*at, &mut shape);
            }
        }
        let shape = Rc::new(shape);
        self.members.symbol_shapes.insert(sym, Rc::clone(&shape));
        shape
    }

    /// What a class or an interface extends, with its own type parameters in it.
    pub(crate) fn bases(&mut self, sym: Sym) -> Rc<[Ty]> {
        let without: Rc<[Ty]> = Rc::new([Ty::UNKNOWN]);
        self.once(
            |this| &mut this.members.bases,
            sym,
            without,
            |this| this.find_bases(sym).into(),
        )
    }

    fn find_bases(&mut self, sym: Sym) -> Vec<Ty> {
        // What a class extends counts more than what an interface with its name does.
        let mut bases = Vec::new();
        let mut of_classes = Vec::new();
        for at in self.decls(sym).iter() {
            let decl = self.decl(*at);
            match decl.kind {
                DeclKind::Class if decl.value != NONE => {
                    let base = self.deeper(Ty::UNKNOWN, |this| this.base_instance(*at, decl));
                    of_classes.push(base);
                }
                DeclKind::Interface => {
                    for base in &decl.bases {
                        let base = self.deeper(Ty::UNKNOWN, |this| this.type_at(at.to(*base)));
                        bases.push(base);
                    }
                }
                _ => {}
            }
        }
        if self.is_incomplete(sym) {
            bases.push(Ty::UNKNOWN);
        }
        of_classes.append(&mut bases);
        of_classes
    }

    /// Classes and interfaces that one extends or implements, the nearest first.
    pub(crate) fn ancestors(&mut self, sym: Sym) -> Rc<[Sym]> {
        if let Some(known) = self.members.ancestors.get(&sym) {
            return Rc::clone(known);
        }
        let all = Rc::from(self.find_ancestors(sym));
        self.members.ancestors.insert(sym, Rc::clone(&all));
        all
    }

    fn find_ancestors(&mut self, sym: Sym) -> Vec<Sym> {
        let mut all = vec![sym];
        let mut next = 0;
        while next < all.len() {
            let at = all[next];
            next += 1;
            let mut bases = self.bases(at).to_vec();
            for decl in self.decls(at).iter() {
                if self.decl(*decl).kind == DeclKind::Class {
                    let implemented = &self.decl(*decl).bases;
                    bases.extend(self.types_at(*decl, implemented));
                }
            }
            while let Some(base) = bases.pop() {
                let base = self.expand(base);
                match self.types.data(base).clone() {
                    Data::Named(sym, _)
                        if all.len() <= MAX_ANCESTORS
                            && self.spend(all.len())
                            && !all.contains(&sym) =>
                    {
                        all.push(sym);
                    }
                    Data::Intersection(parts) if self.spend(parts.len()) => {
                        bases.extend(parts.iter().copied());
                    }
                    _ => {}
                }
            }
        }
        all.remove(0);
        all
    }

    /// The type of the instances of the class that a class extends.
    fn base_instance(&mut self, at: At, decl: &Decl) -> Ty {
        let arguments = decl.base_arguments.iter();
        let arguments = arguments.map(|argument| self.type_at(at.to(*argument)));
        let arguments = arguments.collect::<Vec<_>>();
        let value = self.type_of(at.to(decl.value));
        self.instance_of(value, &arguments)
    }

    /// What `new` returns for a value.
    pub(crate) fn instance_of(&mut self, value: Ty, arguments: &[Ty]) -> Ty {
        let value = self.expand(value);
        match self.types.data(value).clone() {
            Data::Value(sym) if self.decl_with(sym, Meaning::TYPE).is_some() => {
                self.named(sym, arguments)
            }
            Data::Outside => self.outside_with(arguments),
            Data::Intersection(parts) => {
                let parts = parts.iter().map(|part| {
                    self.deeper(Ty::UNKNOWN, |this| this.instance_of(*part, arguments))
                });
                let parts = parts.collect::<Vec<_>>();
                let parts = parts.into_iter().filter(|part| *part != Ty::UNKNOWN);
                let parts = parts.collect::<Vec<_>>();
                match parts.is_empty() {
                    true => Ty::UNKNOWN,
                    false => self.intersection(parts),
                }
            }
            _ => {
                // Each of them can have made it.
                let signatures = self.signatures(value, true);
                let results = signatures.iter();
                let results = results.map(|signature| self.result_with(signature, arguments));
                let results = results.collect::<Vec<_>>();
                match results.is_empty() {
                    true => Ty::UNKNOWN,
                    false => self.union(results),
                }
            }
        }
    }

    /// The types for the type parameters of a class or interface, in all of its declarations.
    pub(crate) fn env_of(&mut self, sym: Sym, arguments: &[Ty], receiver: Ty) -> Env {
        let mut entries = Vec::new();
        for at in self.decls(sym).iter() {
            let decl = self.decl(*at);
            if matches!(decl.kind, DeclKind::Class | DeclKind::Interface) {
                let parameters = decl.type_parameters.iter().map(|number| at.to(*number));
                entries.extend(parameters.zip(arguments.iter().copied()));
                if receiver != Ty::UNKNOWN {
                    entries.push((*at, receiver));
                }
            }
        }
        self.types.add_env(entries)
    }

    /// Puts types for the parameters of a class or interface into what it extends.
    pub(crate) fn with_arguments(
        &mut self,
        ty: Ty,
        sym: Sym,
        arguments: &[Ty],
        receiver: Ty,
    ) -> Ty {
        if !self.types.is_open(ty) {
            return ty;
        }
        let env = self.env_of(sym, arguments, receiver);
        self.substitute(ty, env)
    }

    // Lookups.

    pub(crate) fn property(&mut self, ty: Ty, name: Name) -> Lookup {
        let ty = self.expand(ty);
        self.property_on(ty, name, ty)
    }

    /// A member of a type that `receiver` has because it is one of that type.
    pub(crate) fn property_on(&mut self, ty: Ty, name: Name, receiver: Ty) -> Lookup {
        let key = (ty, name, receiver);
        self.once(
            |this| &mut this.members.lookups,
            key,
            Lookup::Unknown,
            |this| {
                this.deeper(Lookup::Unknown, |this| {
                    this.find_property(ty, name, receiver)
                })
            },
        )
    }

    fn found(&mut self, decls: &[At], env: Env) -> Lookup {
        if decls.len() > MAX_DECLS || !self.types.keep(12 * decls.len() + 64) {
            return Lookup::Unknown;
        }
        let is_optional = decls.iter().any(|at| self.decl(*at).has(flags::OPTIONAL));
        Lookup::Found(Rc::new(Member {
            decls: decls.iter().map(|at| (*at, env)).collect(),
            ty: Source::Decls,
            is_optional,
            is_open: false,
            depth: 0,
        }))
    }

    fn nameless(ty: Ty) -> Lookup {
        Lookup::Found(Rc::new(Member {
            decls: Vec::new(),
            ty: Source::Known(ty),
            is_optional: false,
            is_open: false,
            depth: 0,
        }))
    }

    /// What an index signature says about a member, which nothing has to have.
    fn indexed_member(ty: Ty, is_open: bool) -> Lookup {
        Lookup::Found(Rc::new(Member {
            decls: Vec::new(),
            ty: Source::Known(ty),
            is_optional: true,
            is_open,
            depth: 0,
        }))
    }

    /// A member of something from outside of which not all members are known.
    fn outside_member(&self, name: Name) -> Lookup {
        match self.is_added_outside(name) {
            true => Lookup::Unknown,
            false => Lookup::Outside,
        }
    }

    /// A member that every object has. The library knows all of them.
    fn common_property(&mut self, name: Name, receiver: Ty) -> Lookup {
        match self.library_property(WORDS.object, name, receiver) {
            Lookup::Found(member) => Lookup::Found(member),
            _ => Lookup::No,
        }
    }

    /// Looks up a member of an interface in the library.
    fn library_property(&mut self, interface: Name, name: Name, receiver: Ty) -> Lookup {
        match self.global(interface) {
            Some(sym) => {
                let ty = self.named(sym, &[]);
                self.property_on(ty, name, receiver)
            }
            None => self.outside_member(name),
        }
    }

    fn find_property(&mut self, ty: Ty, name: Name, receiver: Ty) -> Lookup {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Unknown | Data::Any | Data::Top => Lookup::Unknown,
            Data::Outside => self.outside_member(name),
            Data::Never | Data::Void | Data::Undefined | Data::Null => Lookup::No,
            Data::String | Data::Text(_) => self.library_property(WORDS.string, name, receiver),
            Data::Number | Data::Digits(_) => self.library_property(WORDS.number, name, receiver),
            Data::Boolean | Data::True | Data::False => {
                self.library_property(WORDS.boolean, name, receiver)
            }
            Data::BigInt => self.library_property(WORDS.bigint, name, receiver),
            Data::Symbol | Data::Unique(_) => self.library_property(WORDS.symbol, name, receiver),
            Data::Object => self.common_property(name, receiver),
            Data::Named(sym, arguments) => self.named_property(sym, &arguments, name, receiver),
            Data::Alias(..) => Lookup::Unknown,
            Data::Enum(_) | Data::EnumMember(_) => {
                let number = self.library_property(WORDS.number, name, receiver);
                match number {
                    Lookup::No => self.library_property(WORDS.string, name, receiver),
                    found => found,
                }
            }
            Data::Value(sym) => self.value_property(sym, name, receiver),
            Data::Module(space) => match self.export(space, name) {
                Meant::Symbol(sym) => {
                    let decls = self.decls(sym);
                    self.found(&decls, Env::EMPTY)
                }
                Meant::Module(_) => {
                    let inner = self.export(space, name);
                    Self::nameless(self.type_of_meant(inner))
                }
                Meant::Outside => self.outside_member(name),
                Meant::Unknown => Lookup::Unknown,
            },
            Data::Members(at, env) => self.object_property(at, env, name, receiver),
            Data::Function(..) => match self.library_property(WORDS.function, name, receiver) {
                // The code can set properties of functions.
                Lookup::No => Lookup::Unknown,
                found => found,
            },
            Data::Parameter(at) => {
                let bound = self.bound_of(at);
                match bound {
                    Ty::TOP => self.common_property(name, receiver),
                    bound => self.property_on(bound, name, receiver),
                }
            }
            Data::Tuple(parts) => {
                if let Some(index) = DIGITS.get(&name)
                    && let Some((part, _)) = parts.get(*index)
                    && self.spend(*index)
                    && !parts[..=*index].iter().any(|(_, is_rest)| *is_rest)
                {
                    return Self::nameless(*part);
                }
                let array = self.array_of_tuple(&parts);
                self.property_on(array, name, receiver)
            }
            Data::Union(_) => {
                let flat = self.flat(ty);
                match self.types.data(flat).clone() {
                    Data::Union(parts) => self.combined(&parts, name, true),
                    _ => self.property_on(flat, name, receiver),
                }
            }
            Data::Choice(parts) => self.common(&parts, name),
            Data::Intersection(parts) => {
                let flat = self.flat(ty);
                match self.types.data(flat).clone() {
                    Data::Union(parts) => self.combined(&parts, name, true),
                    Data::Intersection(parts) => self.combined(&parts, name, false),
                    // A contradiction, or too many variants.
                    _ => self.combined(&parts, name, false),
                }
            }
            Data::Node(at, env) => self.node_property(at, env, name, receiver),
        }
    }

    /// The member that all of these types have in common. Those without it are not meant, because
    /// the code compiles.
    fn common(&mut self, parts: &[Ty], name: Name) -> Lookup {
        let mut members = Vec::<Rc<Member>>::new();
        let mut outside = 0;
        for part in parts {
            match self.property(*part, name) {
                Lookup::No => {}
                Lookup::Outside => outside += 1,
                Lookup::Unknown => return Lookup::Unknown,
                Lookup::Found(member) => {
                    let decls = |member: &Member| {
                        let decls = member.decls.iter().map(|(at, _)| *at);
                        decls.collect::<FxHashSet<_>>()
                    };
                    let is_same = members.first().is_none_or(|first| {
                        self.spend(first.decls.len()) && decls(first) == decls(&member)
                    });
                    if !is_same {
                        return Lookup::Unknown;
                    }
                    members.push(member);
                }
            }
        }
        let Some(first) = members.first() else {
            return if outside > 0 {
                Lookup::Outside
            } else {
                Lookup::No
            };
        };
        if outside > 0 {
            return Lookup::Unknown;
        }
        let decls = first.decls.clone();
        let is_optional = members.iter().any(|member| member.is_optional);
        self.member_of(&members, decls, (is_optional, false), Source::Choice)
    }

    /// A member that consists of those of several types.
    fn member_of(
        &mut self,
        members: &[Rc<Member>],
        decls: Vec<(At, Env)>,
        (is_optional, is_open): (bool, bool),
        source: fn(Vec<Rc<Member>>) -> Source,
    ) -> Lookup {
        let depth = members.iter().map(|member| member.depth).max().unwrap_or(0) + 1;
        if depth > MAX_MEMBER_DEPTH || !self.types.keep(8 * members.len() + 12 * decls.len() + 64) {
            return Lookup::Unknown;
        }
        let is_open = is_open || members.iter().any(|member| member.is_open);
        Lookup::Found(Rc::new(Member {
            decls,
            ty: source(members.to_vec()),
            is_optional,
            is_open,
            depth,
        }))
    }

    fn combined(&mut self, parts: &[Ty], name: Name, is_union: bool) -> Lookup {
        let mut members = Vec::<Rc<Member>>::new();
        let mut is_unknown = false;
        let mut is_outside = false;
        for part in parts {
            if !self.spend(1) {
                return Lookup::Unknown;
            }
            match self.property(*part, name) {
                Lookup::No => {}
                Lookup::Unknown => is_unknown = true,
                Lookup::Outside => is_outside = true,
                Lookup::Found(member) => {
                    if self.spend(members.len() / 8)
                        && !members.iter().any(|other| Rc::ptr_eq(other, &member))
                    {
                        members.push(member);
                    }
                }
            }
        }
        // The code compiles, so the member exists in every part that nobody knows as well.
        match members.len() {
            0 if is_unknown => Lookup::Unknown,
            0 if is_outside => Lookup::Outside,
            0 => Lookup::No,
            1 if !(is_unknown || is_union && is_outside) => {
                let only = members.into_iter().next();
                only.map_or(Lookup::No, Lookup::Found)
            }
            _ => {
                let mut decls = Vec::new();
                let mut seen = FxHashSet::default();
                for decl in members.iter().flat_map(|member| &member.decls) {
                    if !self.spend(1) || decls.len() == MAX_DECLS {
                        return Lookup::Unknown;
                    }
                    if seen.insert(*decl) {
                        decls.push(*decl);
                    }
                }
                let is_optional = match is_union {
                    true => members.iter().any(|member| member.is_optional),
                    false => members.iter().all(|member| member.is_optional),
                };
                let source = if is_union {
                    Source::Union
                } else {
                    Source::Intersection
                };
                self.member_of(&members, decls, (is_optional, is_unknown), source)
            }
        }
    }

    /// What the index signatures say about a member without a declaration. `None` if they say
    /// nothing.
    pub(crate) fn index_type(&mut self, shape: &Shape, wanted: Index) -> Option<Ty> {
        let mut found = Vec::new();
        for at in &shape.indexes {
            if !self.spend(1) {
                return Some(Ty::UNKNOWN);
            }
            let key = at.to(self.decl(*at).default_type);
            let is_digits = match wanted {
                Index::Number => true,
                Index::Name(name) => DIGITS.contains_key(&name),
                _ => false,
            };
            match (self.type_node(key), wanted) {
                (Type::Keyword(Keyword::Number), _) if is_digits => {
                    return Some(self.type_of_decl(*at));
                }
                (Type::Keyword(Keyword::Symbol), Index::Symbol) => {
                    return Some(self.type_of_decl(*at));
                }
                (Type::Keyword(Keyword::Number), Index::Either) => {}
                (Type::Keyword(Keyword::Number | Keyword::Symbol), _)
                | (Type::Keyword(Keyword::String), Index::Symbol) => continue,
                _ => {}
            }
            let ty = self.type_of_decl(*at);
            if !found.contains(&ty) {
                found.push(ty);
            }
            if found.len() > 1 {
                // Signatures for some texts only, and nobody looked at which ones.
                return Some(Ty::UNKNOWN);
            }
        }
        found.pop()
    }

    /// Whether a class from outside can have an own member in place of one that the project adds to
    /// what it extends. `File` has a `name`, whatever a project adds to `Blob`. Interfaces such as
    /// those for the matchers of a test runner are there to be added to.
    fn can_hide(&self, sym: Sym, inherited: &Member) -> bool {
        self.is_outside(sym)
            && !self.is_complete(sym)
            && self.decl(self.decls(sym)[0]).kind == DeclKind::Class
            && !inherited.decls.iter().all(|(at, _)| self.is_library(*at))
    }

    fn named_property(
        &mut self,
        sym: Sym,
        arguments: &Rc<[Ty]>,
        name: Name,
        receiver: Ty,
    ) -> Lookup {
        let shape = self.symbol_shape(sym);
        if let Some(decls) = shape.instance.get(&name) {
            let env = self.env_of(sym, arguments, receiver);
            return self.found(decls, env);
        }
        if shape.is_broken {
            // It can have a member that comes before the one of what it extends.
            self.cut();
            return Lookup::Unknown;
        }
        let (mut uncertain, mut nameless) = (None, None);
        for base in self.bases(sym).iter() {
            if !self.spend(1) {
                return Lookup::Unknown;
            }
            let base = self.with_arguments(*base, sym, arguments, receiver);
            match self.property_on(base, name, receiver) {
                Lookup::No => {}
                // An index signature says something only if no other base has the member.
                Lookup::Found(member) if member.decls.is_empty() => {
                    nameless.get_or_insert(member);
                }
                Lookup::Found(member) if self.can_hide(sym, &member) => return Lookup::Unknown,
                Lookup::Found(member) => return Lookup::Found(member),
                Lookup::Outside => {
                    uncertain.get_or_insert(Lookup::Outside);
                }
                Lookup::Unknown => uncertain = Some(Lookup::Unknown),
            }
        }
        match uncertain {
            Some(Lookup::Outside) if nameless.is_some() => {}
            Some(uncertain) => return uncertain,
            None => {}
        }
        if let Some(ty) = self.index_type(&shape, Index::Name(name)) {
            let env = self.env_of(sym, arguments, receiver);
            let is_open = self.is_unsure(name);
            return Self::indexed_member(self.substitute(ty, env), is_open);
        }
        if let Some(member) = nameless {
            return Lookup::Found(member);
        }
        if shape.has_computed {
            return Lookup::Unknown;
        }
        if self.is_outside(sym) && !self.is_complete(sym) {
            return self.outside_member(name);
        }
        self.common_property(name, receiver)
    }

    /// Whether the library has all members of an interface.
    fn is_complete(&self, sym: Sym) -> bool {
        let first = self.decls(sym)[0];
        let others = [
            WORDS.array_like,
            WORDS.concat_array,
            WORDS.promise,
            WORDS.promise_like,
            WORDS.iterable,
            WORDS.error,
        ];
        self.is_common_type(first)
            || self.is_library(first) && others.contains(&self.decl(first).name)
    }

    /// Whether this is what the library says about simple values, functions, lists or all objects.
    fn is_common_type(&self, at: At) -> bool {
        let common = [
            WORDS.object,
            WORDS.function,
            WORDS.string,
            WORDS.number,
            WORDS.boolean,
            WORDS.bigint,
            WORDS.symbol,
            WORDS.array,
            WORDS.readonly_array,
        ];
        self.is_library(at) && common.contains(&self.decl(at).name)
    }

    pub(crate) fn is_of_common_type(&self, member: At) -> bool {
        self.parent(member)
            .is_some_and(|at| self.is_common_type(at))
    }

    /// A member of what a name stands for: static members of a class, members of an enum, or what
    /// a namespace exports.
    fn value_property(&mut self, sym: Sym, name: Name, receiver: Ty) -> Lookup {
        if let Some(meant) = self.namespace_member(sym, name) {
            return match meant {
                Meant::Symbol(sym) => {
                    let decls = self.decls(sym);
                    self.found(&decls, Env::EMPTY)
                }
                other => Self::nameless(self.type_of_meant(other)),
            };
        }
        let Some(value) = self.decl_with(sym, Meaning::VALUE) else {
            return Lookup::Unknown;
        };
        let decl = self.decl(value);
        if decl.kind != DeclKind::Class {
            if self.is_outside(sym) {
                return self.outside_member(name);
            }
            return match decl.kind {
                DeclKind::Enum | DeclKind::Namespace => Lookup::No,
                _ => Lookup::Unknown,
            };
        }
        let shape = self.symbol_shape(sym);
        if let Some(decls) = shape.statics.get(&name) {
            return self.found(decls, Env::EMPTY);
        }
        if name == WORDS.prototype {
            return Self::nameless(self.named(sym, &[]));
        }
        if decl.value != NONE {
            let base = self.type_of(value.to(decl.value));
            match self.property_on(base, name, receiver) {
                Lookup::No => {}
                Lookup::Found(member) if self.can_hide(sym, &member) => return Lookup::Unknown,
                found => return found,
            }
        }
        if self.is_outside(sym) {
            return self.outside_member(name);
        }
        match self.library_property(WORDS.function, name, receiver) {
            Lookup::No => Lookup::Unknown,
            found => found,
        }
    }

    fn object_property(&mut self, at: At, env: Env, name: Name, receiver: Ty) -> Lookup {
        let shape = self.shape(at);
        let own = shape.instance.get(&name);
        let last_spread = shape.spreads.last().map(|spread| spread.index);
        if let Some(decls) = own
            && last_spread.is_none_or(|spread| {
                _ = self.spend(self.decl(at).members.len() / 4);
                let position = |index: u32| {
                    let members = &self.decl(at).members;
                    members.iter().position(|member| *member == index)
                };
                decls
                    .last()
                    .is_some_and(|last| position(last.index) > position(spread))
            })
        {
            return self.found(decls, env);
        }
        if shape.is_broken {
            self.cut();
            return Lookup::Unknown;
        }
        // What is spread later wins.
        let mut parts = Vec::new();
        for spread in shape.spreads.iter().rev() {
            if !self.spend(1) {
                return Lookup::Unknown;
            }
            let value = self.decl(*spread).value;
            let ty = self.type_of(spread.to(value));
            let ty = self.substitute(ty, env);
            match self.property(ty, name) {
                Lookup::No => {}
                Lookup::Found(member) if member.is_optional => parts.push(member),
                Lookup::Found(member) => {
                    parts.push(member);
                    break;
                }
                // It could have the name or not.
                Lookup::Outside if own.is_none() && parts.is_empty() => {
                    return Lookup::Outside;
                }
                _ if own.is_none() && parts.is_empty() => return Lookup::Unknown,
                _ => return Lookup::Unknown,
            }
        }
        if let Some(decls) = own
            && parts.iter().all(|member| member.is_optional)
            && let Lookup::Found(member) = self.found(decls, env)
        {
            parts.push(member);
        }
        if let Some(only) = parts.pop() {
            if parts.is_empty() {
                return Lookup::Found(only);
            }
            parts.push(only);
            let decls = parts.iter().flat_map(|member| member.decls.iter().copied());
            let decls = decls.take(MAX_DECLS + 1).collect::<Vec<_>>();
            if decls.len() > MAX_DECLS {
                return Lookup::Unknown;
            }
            return self.member_of(&parts, decls, (false, false), Source::Union);
        }
        if let Some(ty) = self.index_type(&shape, Index::Name(name)) {
            return Self::indexed_member(self.substitute(ty, env), false);
        }
        if shape.has_computed {
            return Lookup::Unknown;
        }
        if !shape.calls.is_empty() || !shape.constructs.is_empty() {
            return self.library_property(WORDS.function, name, receiver);
        }
        self.common_property(name, receiver)
    }

    // Mapped types and others that depend on type parameters.

    fn node_property(&mut self, at: At, env: Env, name: Name, receiver: Ty) -> Lookup {
        let Type::Mapped {
            parameter,
            over,
            renamed,
            template,
            optional,
        } = *self.type_node(at)
        else {
            // It depends on something that is not known here. What it can be at most helps.
            let bound = self.bound_of_node(at, env);
            return match bound {
                Ty::UNKNOWN => Lookup::Unknown,
                bound => self.property_on(bound, name, receiver),
            };
        };
        let keys = self.type_at(at.to(over));
        let keys = self.substitute(keys, env);
        let source = self.mapped_source(at, over);
        let source = source.map(|source| self.substitute(source, env));
        let value = |this: &mut Self, key: Ty| {
            if template == NONE {
                return Ty::ANY;
            }
            let ty = this.type_at(at.to(template));
            let mut entries = vec![(at.to(parameter), key)];
            entries.extend(this.types.env(env).iter().copied());
            let env = this.types.add_env(entries);
            this.substitute(ty, env)
        };
        let key = self.types.add(Data::Text(name));
        if renamed != NONE {
            let ty = self.types.add(Data::Node(at, env));
            if self
                .property_names(ty)
                .is_some_and(|names| !names.contains(&name))
            {
                return Lookup::No;
            }
            let mut entries = vec![(at.to(parameter), key)];
            entries.extend(self.types.env(env).iter().copied());
            let own = self.types.add_env(entries);
            // Only names that stay the same can be followed.
            match self.new_key(at.to(renamed), own) {
                Some(new) if new == key => {}
                _ => return Lookup::Unknown,
            }
        }
        let has_key = self.has_key(keys, name);
        if has_key == Some(false) {
            return Lookup::No;
        }
        if let Some(source) = source {
            return match self.property(source, name) {
                Lookup::Found(member) => {
                    let ty = value(self, key);
                    Lookup::Found(Rc::new(Member {
                        decls: member.decls.clone(),
                        ty: Source::Known(ty),
                        is_optional: optional.unwrap_or(member.is_optional),
                        is_open: member.is_open,
                        depth: 0,
                    }))
                }
                other => other,
            };
        }
        let keys = self.expand(keys);
        let is_index = matches!(self.types.data(keys), Data::String | Data::Number);
        match has_key {
            Some(true) => Lookup::Found(Rc::new(Member {
                decls: Vec::new(),
                ty: Source::Known(value(self, key)),
                is_optional: optional == Some(true) || is_index,
                is_open: false,
                depth: 0,
            })),
            _ => Lookup::Unknown,
        }
    }

    /// What `as` in a mapped type makes of a name. `None` if that is not certain: elsewhere, code
    /// that uses a type shows that it is not `never`, but here `never` leaves out one name.
    fn new_key(&mut self, at: At, env: Env) -> Option<Ty> {
        if let Type::Conditional { yes, no, .. } = *self.type_node(at) {
            let next = if self.condition(at, env)? { yes } else { no };
            return self.deeper(None, |this| this.new_key(at.to(next), env));
        }
        let ty = self.type_at(at);
        let ty = self.substitute(ty, env);
        Some(self.expand(ty))
    }

    /// The type whose members a mapped type goes over: `T` for `keyof T`, or for a parameter that
    /// extends it.
    fn mapped_source(&mut self, at: At, over: u32) -> Option<Ty> {
        match self.type_node(at.to(over)) {
            Type::KeyOf(inner) => Some(self.type_at(at.to(*inner))),
            Type::Name(_) => {
                let ty = self.type_at(at.to(over));
                let Data::Parameter(parameter) = *self.types.data(ty) else {
                    return None;
                };
                let bound = self.decl(parameter).ty;
                match self.type_node(parameter.to(bound)) {
                    // `keyof any` stands for all names.
                    Type::KeyOf(inner) => {
                        let inner = self.type_at(parameter.to(*inner));
                        (inner != Ty::ANY).then_some(inner)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether a type that stands for names contains one. `None` if that is not known.
    pub(crate) fn has_key(&mut self, keys: Ty, name: Name) -> Option<bool> {
        let keys = self.expand(keys);
        match self.types.data(keys).clone() {
            Data::Text(own) | Data::Digits(own) => Some(own == name),
            Data::String | Data::Number | Data::Symbol => Some(true),
            Data::Never => Some(false),
            Data::EnumMember(_) => None,
            Data::Intersection(parts) => {
                let mut is_unknown = !self.spend(parts.len());
                for part in parts.iter() {
                    match self.deeper(None, |this| this.has_key(*part, name)) {
                        Some(true) => {}
                        Some(false) => return Some(false),
                        None => is_unknown = true,
                    }
                }
                (!is_unknown).then_some(true)
            }
            Data::Union(parts) => {
                let mut is_unknown = !self.spend(parts.len());
                for part in parts.iter() {
                    match self.deeper(None, |this| this.has_key(*part, name)) {
                        Some(true) => return Some(true),
                        Some(false) => {}
                        None => is_unknown = true,
                    }
                }
                (!is_unknown).then_some(false)
            }
            Data::Node(at, env) => match *self.type_node(at) {
                Type::KeyOf(inner) => {
                    let inner = self.type_at(at.to(inner));
                    let inner = self.substitute(inner, env);
                    match self.property(inner, name) {
                        Lookup::Found(_) => Some(true),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether types have no name in common, as in `keyof A & keyof B extends never`. `None` if
    /// that is not known.
    pub(crate) fn is_empty(&mut self, keys: Ty) -> Option<bool> {
        let Data::Intersection(parts) = self.types.data(keys).clone() else {
            return None;
        };
        let names = parts.iter().find_map(|part| self.listed_names(*part))?;
        let mut is_unknown = false;
        for name in names {
            match self.has_key(keys, name) {
                Some(true) => return Some(false),
                Some(false) => {}
                None => is_unknown = true,
            }
        }
        (!is_unknown).then_some(true)
    }

    /// The names in a type like `"a" | "b"`.
    fn listed_names(&mut self, ty: Ty) -> Option<Vec<Name>> {
        let ty = self.expand(ty);
        let parts = match self.types.data(ty) {
            Data::Union(parts) => Rc::clone(parts),
            Data::Never => return Some(Vec::new()),
            _ => Rc::from([ty]),
        };
        let mut names = Vec::new();
        for part in parts.iter().take_while(|_| self.budget.spend(1)) {
            match *self.types.data(*part) {
                Data::Text(name) | Data::Digits(name) => names.push(name),
                _ => return None,
            }
        }
        (names.len() == parts.len()).then_some(names)
    }

    /// The names of members that a type certainly has. There can be others.
    pub(crate) fn some_names(&mut self, ty: Ty) -> Rc<[Name]> {
        if let Some(names) = self.property_names(ty) {
            return names;
        }
        let ty = self.expand(ty);
        let shape = match self.types.data(ty).clone() {
            Data::Named(sym, _) => self.symbol_shape(sym),
            Data::Members(at, _) => self.shape(at),
            Data::Intersection(parts) => {
                let mut all = Vec::new();
                for part in parts.iter() {
                    let names = self.deeper(Rc::default(), |this| this.some_names(*part));
                    if all.len() < MAX_NAMES && self.spend(names.len()) {
                        all.extend_from_slice(&names);
                    }
                }
                return all.into();
            }
            _ => return Rc::default(),
        };
        match self.spend(shape.order.len()) {
            true => Rc::from(&shape.order[..]),
            false => Rc::default(),
        }
    }

    /// The names of all members. `None` if there can be others.
    pub(crate) fn property_names(&mut self, ty: Ty) -> Option<Rc<[Name]>> {
        let ty = self.expand(ty);
        self.once(
            |this| &mut this.members.names,
            ty,
            None,
            |this| {
                let names = this.deeper(None, |this| this.find_names(ty));
                let names = names.filter(|names| names.len() <= MAX_NAMES)?;
                let mut seen = FxHashSet::default();
                let names = names.into_iter().filter(|name| seen.insert(*name));
                Some(Rc::from(names.collect::<Vec<_>>()))
            },
        )
    }

    fn find_names(&mut self, ty: Ty) -> Option<Vec<Name>> {
        let mut names = Vec::new();
        match self.types.data(ty).clone() {
            Data::Named(sym, arguments) => {
                let shape = self.symbol_shape(sym);
                if shape.has_computed || !shape.indexes.is_empty() || self.is_outside(sym) {
                    return None;
                }
                names.extend_from_slice(&shape.order);
                for base in self.bases(sym).iter() {
                    let base = self.with_arguments(*base, sym, &arguments, ty);
                    names.extend_from_slice(&self.property_names(base)?);
                }
            }
            Data::Members(at, env) => {
                let shape = self.shape(at);
                if shape.has_computed || !shape.indexes.is_empty() {
                    return None;
                }
                names.extend_from_slice(&shape.order);
                for spread in &shape.spreads {
                    let ty = self.type_of(spread.to(self.decl(*spread).value));
                    let ty = self.substitute(ty, env);
                    names.extend_from_slice(&self.property_names(ty)?);
                }
            }
            Data::Value(sym) => {
                let value = self.decl_with(sym, Meaning::VALUE)?;
                if self.decl(value).kind != DeclKind::Enum {
                    return None;
                }
                names.extend(self.namespace_table(sym).keys().copied());
                names.sort_unstable();
            }
            Data::Intersection(parts) => {
                for part in parts.iter() {
                    names.extend_from_slice(&self.property_names(*part)?);
                }
            }
            Data::Union(parts) => {
                let mut parts = parts.iter();
                let first = self.property_names(*parts.next()?)?;
                names.extend_from_slice(&first);
                for part in parts {
                    let others = self.property_names(*part)?;
                    if !self.spend(others.len() + names.len()) {
                        return None;
                    }
                    let others = others.iter().collect::<FxHashSet<_>>();
                    names.retain(|name| others.contains(name));
                }
            }
            Data::Node(at, env) => {
                let Type::Mapped {
                    parameter,
                    over,
                    renamed,
                    ..
                } = *self.type_node(at)
                else {
                    return None;
                };
                let keys = self.type_at(at.to(over));
                let keys = self.substitute(keys, env);
                let keys = self.expand(keys);
                let parts = match self.types.data(keys).clone() {
                    Data::Union(parts) => parts.to_vec(),
                    Data::Never => Vec::new(),
                    _ => vec![keys],
                };
                for part in parts {
                    let part = self.expand(part);
                    match *self.types.data(part) {
                        Data::Text(name) | Data::Digits(name) if renamed == NONE => {
                            names.push(name);
                        }
                        Data::Text(_) | Data::Digits(_) => {
                            let mut entries = vec![(at.to(parameter), part)];
                            entries.extend(self.types.env(env).iter().copied());
                            let own = self.types.add_env(entries);
                            let new = self.new_key(at.to(renamed), own)?;
                            match *self.types.data(new) {
                                Data::Text(name) | Data::Digits(name) => names.push(name),
                                Data::Never => {}
                                _ => return None,
                            }
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
        (names.len() <= 4 * MAX_NAMES && self.spend(names.len())).then_some(names)
    }

    // Types of members.

    pub(crate) fn type_of_member(&mut self, member: &Member) -> Ty {
        match &member.ty {
            Source::Known(ty) => *ty,
            Source::Decls => {
                let decls = member.decls.iter().map(|(at, _)| *at);
                let decls = decls.collect::<SmallVec<[At; 4]>>();
                let ty = self.type_of_decls(&decls);
                match member.decls.first() {
                    Some((_, env)) => self.substitute(ty, *env),
                    None => ty,
                }
            }
            Source::Union(parts) => {
                let parts = parts
                    .iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.type_of_member(part)));
                let parts = parts.collect();
                self.union(parts)
            }
            Source::Choice(parts) => {
                let parts = parts
                    .iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.type_of_member(part)));
                let parts = parts.collect();
                self.choice(parts)
            }
            Source::Intersection(parts) => {
                let parts = parts
                    .iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.type_of_member(part)));
                let parts = parts.collect();
                self.intersection(parts)
            }
        }
    }

    /// The type of a member, or [`Ty::UNKNOWN`] if nobody knows it.
    pub(crate) fn property_type(&mut self, ty: Ty, name: Name) -> Ty {
        let receiver = self.expand(ty);
        self.property_type_on(ty, name, receiver)
    }

    /// The type of a member that only a package knows. What the project puts into the type can be in
    /// it, as in `Request<Body>`.
    pub(crate) fn type_in_outside(&mut self, ty: Ty) -> Ty {
        match self.types.data(ty).clone() {
            Data::Value(_) | Data::Module(_) => Ty::OUTSIDE,
            // Members that the project adds say nothing about the others.
            Data::Named(sym, arguments) if self.is_outside(sym) => self.outside_with(&arguments),
            Data::Choice(parts) => {
                let mut parts = parts.iter();
                match parts.all(|part| self.type_in_outside(*part) == Ty::OUTSIDE) {
                    true => Ty::OUTSIDE,
                    false => Ty::UNKNOWN,
                }
            }
            _ => self.outside_with(&[ty]),
        }
    }

    /// The same if `this` is something else in the member.
    pub(crate) fn property_type_on(&mut self, ty: Ty, name: Name, receiver: Ty) -> Ty {
        let ty = self.expand(ty);
        match self.property_on(ty, name, receiver) {
            Lookup::Found(member) => self.type_of_member(&member),
            Lookup::Outside => self.type_in_outside(ty),
            Lookup::No | Lookup::Unknown => Ty::UNKNOWN,
        }
    }

    /// What a type parameter extends, or [`Ty::TOP`].
    pub(crate) fn bound_of(&mut self, at: At) -> Ty {
        let decl = self.decl(at);
        match decl.kind {
            DeclKind::Class | DeclKind::Interface => {
                // `this`, with the parameters of the class as they are.
                let sym = self.symbol_of(at);
                let arguments = decl.type_parameters.iter();
                let arguments = arguments.map(|number| self.parameter(at.to(*number)));
                let arguments = arguments.collect::<Vec<_>>();
                self.named(sym, &arguments)
            }
            _ => match some(decl.ty) {
                Some(bound) => self.deeper(Ty::UNKNOWN, |this| {
                    let bound = this.type_at(at.to(bound));
                    this.expand(bound)
                }),
                None => Ty::TOP,
            },
        }
    }
}
