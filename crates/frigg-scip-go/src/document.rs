//! Pairs a full Go parse with stored declaration keys to emit SCIP definitions,
//! interface implementations and references. Nonblank identifiers skipped during
//! recovery or resolution still get open occurrences at their token ranges.

use std::collections::BTreeMap;
use std::ops::Range;

use frigg_scip::{Definition, Key, SymbolKind, Writer};
use rustc_hash::FxHashMap;

use crate::Go;
use crate::ast::{Decl, DeclData, File, ImportKind, Params};
use crate::lexer::{Tok, Token};
use crate::names::Name;
use crate::parser;
use crate::project::{Answer, DeclInfo, Found, Imported, Kind, Picked, Question, Text};
use crate::resolver::{Resolver, Target, View};
use crate::scope::Scope;
use crate::types::{Form, Ty, Tys};

impl Kind {
    fn symbol_kind(self) -> SymbolKind {
        match self {
            Self::Function => SymbolKind::Function,
            Self::Method => SymbolKind::Method,
            Self::Struct => SymbolKind::Struct,
            Self::Interface => SymbolKind::Interface,
            Self::Type => SymbolKind::Type,
            Self::Alias => SymbolKind::TypeAlias,
            Self::Var => SymbolKind::Variable,
            Self::Const => SymbolKind::Constant,
        }
    }
}

impl<'a> Resolver<'a, '_> {
    fn file(&mut self, file: &'a File) {
        if let Some(package) = &file.package {
            let target = Target::Key(self.own.package.key);
            match self.own.is_first {
                true => self.define(package.ident, target, SymbolKind::Package, None),
                false => self.link(package.ident, target),
            }
        }
        for (import, imported) in file.imports.iter().zip(&self.own.imports) {
            if let ImportKind::Named(ident) = import.kind {
                self.link(ident, imported.target());
            }
        }
        for (decl, info) in self.own.decls(file) {
            self.env.decl = info.keys.iter().flatten().next().copied();
            self.env.literals = info.literals;
            self.env.params = Tys::NONE;
            self.env.scope = Scope::default();
            self.decl(decl, info);
        }
    }

    fn decl(&mut self, decl: &'a Decl, info: DeclInfo<'_>) {
        let kind = Kind::of(decl);
        for (name, key) in decl.names.iter().zip(info.keys) {
            let Some(key) = *key else { continue };
            let ty = matches!(kind, Kind::Var | Kind::Const).then(|| {
                self.type_of(Found {
                    key,
                    kind,
                    is_generic: false,
                    is_std: false,
                })
            });
            self.define(name.ident, Target::Key(key), kind.symbol_kind(), ty);
        }
        match &decl.data {
            DeclData::Function {
                receiver,
                type_params,
                signature,
                body,
            } => {
                let mut own = None;
                if let Some(receiver) = receiver {
                    let mut ty = self.name(receiver.base.ident, false).ty;
                    if receiver.is_pointer {
                        ty = self.make(Form::Pointer(ty));
                    }
                    own = Some((receiver.name, ty));
                }
                // Type parameters and ordinary parameters share a scope.
                self.type_params(decl, type_params);
                self.signature(signature, true);
                // The receiver is visible in the body, not in the signature.
                if let Some((name, ty)) = own {
                    self.declare_local(name, SymbolKind::Parameter, ty);
                }
                if let Some(body) = body {
                    self.function_body(body);
                }
            }
            DeclData::Type { params, ty, .. } => {
                self.type_params(decl, params);
                self.ty(ty);
            }
            DeclData::Var { ty, values } | DeclData::Const { ty, values, .. } => {
                for expr in ty.iter().chain(values) {
                    self.expr(expr);
                }
            }
        }
    }

    fn type_params(&mut self, decl: &'a Decl, params: &'a [Params]) {
        self.bind_type_params(&decl.data);
        for group in params {
            self.constraint_type(&group.ty);
        }
    }

    /// Named project type after at most one pointer indirection.
    fn key_of_type(&self, ty: Ty) -> Option<Key> {
        let ty = match self.form(ty) {
            Form::Pointer(inner) => inner,
            _ => ty,
        };
        match self.form(ty) {
            Form::Named(key, _) if self.types.is_own(ty) => Some(key),
            _ => None,
        }
    }

    /// Excludes methods inherited from embedded interfaces.
    fn declared_methods(&mut self, key: Key) -> Vec<(Name, Key)> {
        let ty = self.right_side(key);
        let Form::Interface(number, _) = self.form(ty) else {
            return Vec::new();
        };
        let methods = self.interface_info(number).methods.iter();
        let methods = methods.filter_map(|method| match method.target {
            Target::Key(key) => Some((method.name, key)),
            _ => None,
        });
        methods.collect()
    }

    fn all_implemented(
        &mut self,
        file: &File,
        open: &mut BTreeMap<Key, u32>,
    ) -> FxHashMap<Key, Vec<Key>> {
        // Implementation links include test declarations even outside test files.
        self.sees_tests = true;
        let mut all = FxHashMap::<Key, Vec<Key>>::default();
        let mut with_methods = BTreeMap::<Name, Vec<(Name, Key)>>::new();
        for (decl, info) in self.own.decls(file) {
            if let (Some(receiver), [Some(key)]) = (info.receiver, info.keys) {
                let method = (decl.names[0].ident.name, *key);
                with_methods.entry(receiver).or_default().push(method);
            }
            if let ([Some(key)], DeclData::Type { .. }) = (info.keys, &decl.data) {
                let ty = decl.names[0].ident.name;
                if let Some(Picked::One(found)) = self.in_package(self.own.package, ty) {
                    let implemented = self.implements(found);
                    if self.is_over() {
                        self.is_cut = true;
                        return all;
                    }
                    all.insert(*key, implemented.interfaces.clone());
                    // One marker per target in this document, at the first potential implementer.
                    for target in &implemented.open {
                        open.entry(*target).or_insert(decl.names[0].ident.at);
                    }
                }
                if Kind::of(decl) == Kind::Interface {
                    with_methods
                        .entry(ty)
                        .or_default()
                        .extend(self.declared_methods(*key));
                }
            }
        }
        for (ty, methods) in with_methods {
            let pairs = self.method_implements(self.own.package, ty, &methods);
            if self.is_over() {
                self.is_cut = true;
                break;
            }
            for (own, target) in pairs {
                all.entry(own).or_default().push(target);
            }
        }
        for targets in all.values_mut() {
            targets.sort_unstable();
            targets.dedup();
        }
        all
    }
}

impl Imported {
    pub(crate) fn target(self) -> Target {
        match self {
            Self::Package(package) => package.target(Target::Key(package.key)),
            Self::Unclear => Target::Open,
            Self::Missing(path) | Self::Outside(path) => Target::Foreign(path),
            Self::Unnamed { .. } => Target::Outside,
        }
    }
}

pub(crate) fn write(
    path: &str,
    text: &str,
    tokens: &[Token],
    view: &View<'_>,
    out: &mut Writer<'_, Go>,
) {
    let idents = tokens.iter().filter(|token| token.kind == Tok::Ident);
    let idents = idents.map(|token| token.start as usize..token.end as usize);
    let idents = idents.filter(|place| &text[place.clone()] != "_");
    // Without matching project facts, no identifier can safely resolve.
    let Some(Answer::File(own)) = view.ask(Question::File(frigg_scip::Name::of(path))) else {
        return idents.for_each(|place| out.open(place));
    };
    let file = &parser::parse(text, tokens, false);
    if !own.is_of(file) {
        return idents.for_each(|place| out.open(place));
    }
    let mut resolver = Resolver::new(view, path, file, own);
    // A fixed allowance covers small files; the variable cost scales with source bytes.
    resolver.limit = 50_000 + 40 * text.len();
    resolver.file(file);
    resolver.limit = usize::MAX;

    // Reserve space for definitions before references: other files may link to them.
    resolver.reserve = 200_000 + 5 * text.len() as u64;
    resolver.embedder_steps = 1_500_000 + 50 * text.len();
    let mut open = BTreeMap::new();
    let implemented = resolver.all_implemented(file, &mut open);
    resolver.reserve = 0;
    let mut definitions = std::mem::take(&mut resolver.definitions);
    definitions.sort_by_key(|definition| definition.at);
    let mut defined = definitions.iter().peekable();
    for place in idents.clone() {
        while let Some(definition) =
            defined.next_if(|definition| definition.at as usize <= place.start)
        {
            let mut what = Definition::new(&text[place.clone()], definition.kind);
            what.of_type = definition.ty.and_then(|ty| resolver.key_of_type(ty));
            match definition.target {
                Target::Key(key) => {
                    what.implements = implemented.get(&key).map_or(&[], |keys| keys);
                    out.define(place.clone(), key, what);
                    if own.alternatives.binary_search(&key).is_ok() {
                        // A zero-width open marker at the definition signals incomplete
                        // coverage without adding a use or obscuring the name under the cursor.
                        out.open_as(place.start..place.start, what.name);
                    }
                }
                Target::Local(number) => {
                    out.define(place.clone(), frigg_scip::Target::Local(number), what);
                }
                _ => out.open(place.clone()),
            }
        }
    }
    for (target, at) in open {
        out.open_implementation(at as usize, target);
    }

    let paths = file.imports.iter().map(|import| &*import.path);
    let paths = paths.map(|path| (Text::of(path), path));
    let paths = paths.collect::<FxHashMap<_, _>>();
    let mut write = |place: Range<usize>, target| match target {
        Target::Key(key) | Target::Std(key) => out.refer(place, key),
        Target::Local(number) => out.refer(place, frigg_scip::Target::Local(number)),
        Target::Open | Target::Member => out.open(place),
        Target::Outside => out.outside(place),
        Target::Foreign(package) | Target::InForeign(package) => {
            let is_name = matches!(target, Target::InForeign(_));
            let name = is_name.then(|| &text[place.clone()]);
            match paths.get(&package) {
                Some(path) => out.outside_in(place, path, name),
                None => out.outside(place),
            }
        }
    };
    let mut members = FxHashMap::<Name, bool>::default();
    let mut links = std::mem::take(&mut resolver.links);
    links.sort_by_key(|link| link.at);
    let mut links = links.into_iter().peekable();
    let mut defined = definitions.iter().peekable();
    for place in idents {
        let at = place.start as u32;
        let mut is_known = false;
        while let Some(link) = links.next_if(|link| link.at <= at) {
            is_known |= link.at == at;
            let target = match link.target {
                Target::Member => {
                    let is_member = members.entry(link.name).or_insert_with(|| {
                        resolver.local_members.contains(&link.name)
                            || view.ask(Question::Member(link.name)).is_some()
                    });
                    if *is_member {
                        Target::Open
                    } else {
                        Target::Outside
                    }
                }
                target => target,
            };
            write(place.clone(), target);
        }
        while defined.next_if(|definition| definition.at <= at).is_some() {
            is_known = true;
        }
        // Skipped or over-nested text still needs an open occurrence.
        if !is_known {
            write(place, Target::Open);
        }
    }
    for (import, imported) in file.imports.iter().zip(&own.imports) {
        let start = import.at as usize;
        let place = start..start + import.path.len();
        write(place, imported.target());
    }

    // Prevent reuse of a truncated document as a complete result.
    if resolver.is_cut {
        let _ = resolver.budget.spend(usize::MAX);
    }
}
