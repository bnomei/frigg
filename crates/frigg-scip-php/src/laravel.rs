//! Resolve Laravel and Livewire magic members and infer Eloquent model dependencies.
//! Prefer explicit project declarations over conventions; leave dynamic overrides unresolved.

use std::borrow::Cow;
use std::sync::LazyLock;

use frigg_scip::Name;
use rustc_hash::FxHashSet;

use crate::facts::{ClassKind, Member, Space, Visibility};
use crate::infer::{Infer, Others, Passed, Targets, Wanted};
use crate::inherit::{Found, Way};
use crate::project::{Answer, MODEL, Origin, Question};
use crate::templates::SetupKind;
use crate::types::{Related, Ty, class_name};
use crate::view::{Choice, Instance, ProjectView};

const BUILDER: &str = "Illuminate\\Database\\Eloquent\\Builder";
const COLLECTION: &str = "Illuminate\\Database\\Eloquent\\Collection";
const FACTORY: &str = "Illuminate\\Database\\Eloquent\\Factories\\Factory";
const RELATION: &str = "Illuminate\\Database\\Eloquent\\Relations\\Relation";
const ATTRIBUTE: &str = "Illuminate\\Database\\Eloquent\\Casts\\Attribute";
const FACADE: &str = "Illuminate\\Support\\Facades\\Facade";
/// Higher-order proxies for `$collection->each->name()` and `tap($object)->name()`.
const EACH: &str = "Illuminate\\Support\\HigherOrderCollectionProxy";
const TAP: &str = "Illuminate\\Support\\HigherOrderTapProxy";
const OPTIONAL: &str = "Illuminate\\Support\\Optional";

/// Default auth model when `config/auth.php` supplies no override.
const USER: &str = "App\\Models\\User";

const RELATED: usize = 32;

/// Bound recursive inference through methods that return other calls.
const MAX_CHAINED: usize = 5;

static RELATIONS: LazyLock<FxHashSet<Name>> = LazyLock::new(|| {
    let relations = [
        "BelongsTo",
        "BelongsToMany",
        "HasMany",
        "HasManyThrough",
        "HasOne",
        "HasOneOrMany",
        "HasOneThrough",
        "MorphMany",
        "MorphOne",
        "MorphOneOrMany",
        "MorphTo",
        "MorphToMany",
    ];
    let relations =
        relations.map(|name| format!("Illuminate\\Database\\Eloquent\\Relations\\{name}"));
    relations.iter().map(|name| class_name(name)).collect()
});

/// Framework classes whose bare names omit the concrete model or value type.
static VAGUE: LazyLock<[Name; 6]> = LazyLock::new(|| {
    [
        ATTRIBUTE,
        BUILDER,
        COLLECTION,
        FACTORY,
        RELATION,
        "Illuminate\\Support\\Collection",
    ]
    .map(class_name)
});

pub(crate) fn is_relation(ty: &Ty) -> bool {
    matches!(ty, Ty::Class((name, _)) if RELATIONS.contains(name))
}

pub(crate) fn is_vague(ty: &Ty) -> bool {
    let mut parts = ty.alternatives().iter();
    parts.any(|ty| match ty {
        Ty::Class((name, parts)) if parts.is_empty() => {
            VAGUE.contains(name) || RELATIONS.contains(name)
        }
        _ => false,
    })
}

const RELATES: [&str; 11] = [
    "belongsTo",
    "belongsToMany",
    "hasMany",
    "hasManyThrough",
    "hasOne",
    "hasOneThrough",
    "morphMany",
    "morphOne",
    "morphTo",
    "morphToMany",
    "morphedByMany",
];

/// Index scopes and computed properties under their call-site names, e.g. `scopeActive` as `active`.
pub(crate) fn other_name(member: &Member) -> Option<(Space, Name)> {
    if member.space != Space::Method {
        return None;
    }
    let text = &*member.text;
    let is_word = |name: &&str| name.starts_with(|first: char| first.is_ascii_uppercase());
    if let Some(scope) = text.strip_prefix("scope").filter(is_word) {
        return Some((Space::Method, class_name(scope)));
    }
    let getter = text.strip_prefix("get").filter(is_word);
    let mut ends = ["Attribute", "Property"].into_iter();
    let getter = getter.and_then(|name| ends.find_map(|end| name.strip_suffix(end)));
    if let Some(getter) = getter.filter(|name| !name.is_empty()) {
        return Some((Space::Property, accessor(getter)));
    }
    let signature = &member.signature;
    let mut types = [&signature.native, &signature.doc].into_iter().flatten();
    let mut calls = signature.chains.iter().flat_map(|chain| &chain.calls);
    let is_property = types.any(|ty| is_relation(ty) || *ty == Ty::class(VAGUE[0]))
        || calls.any(|call| RELATES.contains(&&*call.method));
    is_property.then(|| (Space::Property, accessor(text)))
}

/// Use a synthetic key so accessor aliases cannot collide with declared properties.
pub(crate) fn accessor(property: &str) -> Name {
    class_name(&format!("->{}", as_method(property)))
}

/// Normalize `full_name` for case-insensitive matching against `fullName()`.
pub(crate) fn as_method(property: &str) -> Cow<'_, str> {
    match property.trim_start_matches('_').contains('_') {
        true => property.replace('_', "").into(),
        false => property.into(),
    }
}

/// Alternative ways to customize an Eloquent model's factory, builder or collection.
struct Said {
    method: &'static str,
    property: &'static str,
    attribute: &'static str,
    /// Trait whose generic argument names the related class in PHPDoc.
    through: &'static str,
}

const SAYS_FACTORY: Said = Said {
    method: "newFactory",
    property: "factory",
    attribute: "Illuminate\\Database\\Eloquent\\Attributes\\UseFactory",
    through: "Illuminate\\Database\\Eloquent\\Factories\\HasFactory",
};
const SAYS_BUILDER: Said = Said {
    method: "newEloquentBuilder",
    property: "builder",
    attribute: "Illuminate\\Database\\Eloquent\\Attributes\\UseEloquentBuilder",
    through: "Illuminate\\Database\\Eloquent\\HasBuilder",
};
const SAYS_COLLECTION: Said = Said {
    method: "newCollection",
    property: "collectionClass",
    attribute: "Illuminate\\Database\\Eloquent\\Attributes\\CollectedBy",
    through: "Illuminate\\Database\\Eloquent\\HasCollection",
};

fn named_by(ty: &Ty) -> Option<Name> {
    match ty {
        Ty::ClassName(class) => match &**class {
            Ty::Class((name, _)) => Some(*name),
            _ => None,
        },
        Ty::Text(text) if text.is_qualified => Some(text.class),
        _ => None,
    }
}

impl<'v> ProjectView<'v, '_> {
    pub(crate) fn behind(&self, mixin: &Ty, instance: &Instance<'v>) -> Ty {
        let mixin = self.fill(mixin, &instance.meaning).without_null();
        let Ty::Related((kind, of)) = &mixin else {
            return mixin;
        };
        let object = instance.object();
        let of = of.map(&mut |part| matches!(part, Ty::Static(_)).then(|| object.clone()));
        self.related(*kind, &of)
    }

    /// Interpret the related-type markers from `std/laravel.php` for a concrete receiver.
    pub(crate) fn related(&self, kind: Related, of: &Ty) -> Ty {
        if !self.budget.spend(RELATED + of.work()) {
            return Ty::Unknown;
        }
        if kind == Related::User {
            return self.user();
        }
        let of = of.without_null();
        let parts = of.alternatives().iter().map(|of| match kind {
            Related::Factory => self.factory(of),
            Related::Builder => self.class_for(of, &SAYS_BUILDER, BUILDER, [of.clone()]),
            Related::Collection => {
                self.class_for(of, &SAYS_COLLECTION, COLLECTION, [Ty::Scalar, of.clone()])
            }
            Related::Model => self.model(of),
            Related::One => self.counted(of, Ty::Scalar),
            Related::Many => self.counted(of, Ty::any_array()),
            Related::Made => {
                let count = match of {
                    Ty::Class((_, parts)) => parts.get(1),
                    _ => None,
                };
                let model = self.model(of);
                match count {
                    Some(Ty::Scalar) => model,
                    Some(Ty::Array(_)) => self.related(Related::Collection, &model),
                    _ => self.related(Related::Collection, &model).or(model),
                }
            }
            Related::User | Related::Number => Ty::Unknown,
        });
        Ty::union(parts)
    }

    /// Encode factory cardinality in the second type argument: scalar for one, array for many.
    /// An unknown count allows either a model or a collection.
    fn counted(&self, factory: &Ty, count: Ty) -> Ty {
        match factory {
            Ty::Class((name, _)) => Ty::Class((*name, vec![self.model(factory), count])),
            _ => Ty::Unknown,
        }
    }

    /// An intersection can include both a model and unrelated interfaces.
    fn model_class(&self, model: &Ty) -> Option<Instance<'v>> {
        let parts = match model {
            Ty::Intersection(parts) => parts,
            model => std::slice::from_ref(model),
        };
        parts.iter().find_map(|part| match part {
            Ty::Class((name, arguments)) => match self.instance(*name, arguments) {
                Choice::One(instance)
                    if self.is_a(instance.meaning.own, class_name(MODEL)) == Some(true) =>
                {
                    Some(instance)
                }
                _ => None,
            },
            _ => None,
        })
    }

    /// Distinguish an unreadable override from an absent one before applying conventions.
    fn said(&self, model: &Instance<'v>, said: &Said) -> Choice<Name> {
        if let Some(found) = self.of_project(model, Space::Method, said.method) {
            let signature = &found.member.facts.signature;
            let start = match &signature.chains[..] {
                // `PostFactory::new()` identifies the concrete factory despite a generic return type.
                [chain]
                    if chain
                        .calls
                        .iter()
                        .take(1)
                        .all(|call| &*call.method == "new") =>
                {
                    Some(&chain.start)
                }
                _ => None,
            };
            let mut types = [start, signature.doc.as_ref(), signature.native.as_ref()]
                .into_iter()
                .flatten();
            let class = types.find_map(|ty| match ty {
                Ty::Class((name, _)) if self.is_of_project(*name) => Some(*name),
                _ => None,
            });
            return class.map_or(Choice::Unclear, Choice::One);
        }
        let mut attributes = model.class.header.attributes.iter();
        let attribute = class_name(said.attribute);
        let attribute = attributes.find(|(name, _)| *name == attribute);
        let property = || {
            let found = self.of_project(model, Space::Property, said.property)?;
            named_by(found.member.facts.signature.default.as_ref()?)
        };
        let comment = || {
            let bindings = self.as_parent(model, class_name(said.through))?;
            match bindings.first()? {
                (_, Ty::Class((name, _))) => Some(*name),
                _ => None,
            }
        };
        let class = attribute.map(|(_, class)| *class);
        let class = class.or_else(property).or_else(comment);
        class.map_or(Choice::Nothing, Choice::One)
    }

    fn is_of_project(&self, class: Name) -> bool {
        matches!(self.class(class), Choice::One(class) if class.origin == Origin::Project)
    }

    /// Framework hooks may be protected; require project provenance, not public visibility.
    fn of_project(&self, instance: &Instance<'v>, space: Space, name: &str) -> Option<Found<'v>> {
        let found = self.found(instance, space, space.name(name))?;
        let is_usable = found.origin == Origin::Project
            && !found.is_unsure
            && found.visibility != Visibility::Private;
        is_usable.then_some(found)
    }

    fn class_for<const N: usize>(
        &self,
        model: &Ty,
        said: &Said,
        otherwise: &str,
        arguments: [Ty; N],
    ) -> Ty {
        let model = self.model_class(model);
        let class = match model.map_or(Choice::Nothing, |model| self.said(&model, said)) {
            Choice::One(class) => class,
            Choice::Nothing => class_name(otherwise),
            Choice::Unclear => return Ty::Unknown,
        };
        let Choice::One(entry) = self.class(class) else {
            return Ty::class(class);
        };
        let count = entry.header.templates.len();
        let arguments = match count <= N {
            // A single collection type argument represents the model, not the key.
            true => arguments.into_iter().skip(N - count).collect(),
            false => Vec::new(),
        };
        Ty::Class((class, arguments))
    }

    fn factory(&self, model: &Ty) -> Ty {
        let Some(instance) = self.model_class(model) else {
            return Ty::Unknown;
        };
        let class = match self.said(&instance, &SAYS_FACTORY) {
            Choice::One(class) => class,
            Choice::Unclear => return Ty::Unknown,
            Choice::Nothing => match self.counterpart(&instance) {
                Choice::One(class) if self.is_a(class, class_name(FACTORY)) == Some(true) => class,
                Choice::Unclear => return Ty::Unknown,
                // Retain the model binding even if the concrete factory is unavailable.
                _ => class_name(FACTORY),
            },
        };
        Ty::Class((class, vec![model.clone(), Ty::Scalar]))
    }

    /// Prefer an explicit model, then naming conventions, then the factory's generic binding.
    fn model(&self, factory: &Ty) -> Ty {
        let Ty::Class((name, arguments)) = factory else {
            return Ty::Unknown;
        };
        let Choice::One(instance) = self.instance(*name, arguments) else {
            return Ty::Unknown;
        };
        if instance.class.origin == Origin::Project {
            let said = self.of_project(&instance, Space::Property, "model");
            let said = said.and_then(|said| said.member.facts.signature.default.as_ref());
            if let Some(model) = said.and_then(named_by) {
                return Ty::class(model);
            }
            if let Choice::One(model) = self.counterpart(&instance) {
                return Ty::class(model);
            }
        }
        let bindings = self.as_parent(&instance, class_name(FACTORY));
        let model = bindings.and_then(|bindings| bindings.into_iter().next());
        model.map_or(Ty::Unknown, |(_, model)| model)
    }

    /// Pair models and factories by convention only when no custom name resolver
    /// is registered. A resolver with an unknown result still overrides the default.
    fn counterpart(&self, instance: &Instance<'v>) -> Choice<Name> {
        if !matches!(self.setup(SetupKind::FactoryNames, ""), Choice::Nothing) {
            return Choice::Unclear;
        }
        match self.ask(Question::Counterpart(instance.class.key)) {
            Some(Answer::Alias(name)) => match self.class(name) {
                Choice::One(class) if class.origin == Origin::Project => Choice::One(name),
                Choice::Unclear => Choice::Unclear,
                _ => Choice::Nothing,
            },
            _ => Choice::Unclear,
        }
    }

    fn user(&self) -> Ty {
        let class = match self.setup(SetupKind::User, "") {
            Choice::One(class) => class,
            Choice::Nothing => USER,
            Choice::Unclear => return Ty::Unknown,
        };
        let class = class_name(class);
        match self.is_of_project(class) {
            true => Ty::class(class),
            false => Ty::Unknown,
        }
    }
}

impl<'v> Infer<'v, '_> {
    /// Laravel magic dispatch requires a resolvable Eloquent base model, whether
    /// supplied by the project or by the bundled stubs.
    pub(crate) fn has_laravel(&self) -> bool {
        *self
            .has_laravel
            .get_or_init(|| matches!(self.view.class(class_name(MODEL)), Choice::One(_)))
    }

    /// Try Laravel magic dispatch after ordinary lookup. False leaves other fallbacks available.
    pub(crate) fn add_magic(
        &self,
        object: &Ty,
        instance: &Instance<'v>,
        wanted: Wanted<'_>,
        targets: &mut Targets<'v>,
        add: &dyn Fn(&Ty, Wanted<'_>, &mut Targets<'v>),
    ) -> bool {
        if !self.has_laravel() || wanted.space == Space::Constant {
            return false;
        }
        let class = instance.class.header.name;
        let is = |parent: &str| self.is_a(class, class_name(parent)) == Some(true);
        let is_method = wanted.space == Space::Method;
        if is(MODEL) {
            return match is_method {
                true => {
                    let query = self.view.related(Related::Builder, object);
                    // Model calls can forward to the builder without a declared model method.
                    if self.view.is_of_project(class_name(BUILDER)) {
                        let from = None;
                        add(&query, Wanted { from, ..wanted }, targets);
                        return true;
                    }
                    self.add_scope(object, query, wanted.text, targets)
                }
                false => {
                    self.add_attribute(object, instance, wanted.text, targets);
                    true
                }
            };
        }
        for parent in [BUILDER, RELATION] {
            if is_method && is(parent) {
                let model = self.view.as_parent(instance, class_name(parent));
                let model = model.and_then(|bindings| bindings.into_iter().next());
                let model = model.map_or(Ty::Unknown, |(_, model)| model);
                return self.add_scope(&model, object.clone(), wanted.text, targets);
            }
        }
        if is_method && is(FACTORY) {
            // `->hasPosts(3)` and `->forUser()`
            let is_magic = ["for", "has"]
                .iter()
                .any(|start| wanted.text.starts_with(start));
            targets.known.extend(is_magic.then(|| object.clone()));
            return is_magic;
        }
        if is_method && is(FACADE) {
            let accessor = self
                .view
                .of_project(instance, Space::Method, "getFacadeAccessor");
            let chains = accessor.map_or(&[][..], |found| &found.member.facts.signature.chains);
            let class = match chains {
                [chain] if chain.calls.is_empty() => named_by(&chain.start),
                _ => None,
            };
            let from = None;
            if let Some(class) = class {
                add(&Ty::class(class), Wanted { from, ..wanted }, targets);
            }
            return class.is_some();
        }
        let names = [Name::of("TValue"), Name::of("TTarget")];
        let mut bindings = instance.meaning.bindings.iter();
        if class == class_name(OPTIONAL) && bindings.any(|(_, inner)| inner.is_unknown()) {
            targets.add(Others::Unknown);
            return true;
        }
        let is_tap = class == class_name(TAP);
        if (is_tap || class == class_name(EACH))
            && let Some((_, inner)) = bindings.find(|(name, _)| names.contains(name))
        {
            let start = targets.found.len();
            let from = None;
            add(inner, Wanted { from, ..wanted }, targets);
            // `tap` returns the receiver; a collection proxy need not return the invoked method's type.
            for (found, object) in &mut targets.found[start..] {
                found.way = Way::Passed;
                if !is_tap {
                    *object = Ty::Unknown;
                }
            }
            return true;
        }
        false
    }

    /// Bind the implicit query argument when a builder dispatches to a model scope.
    fn add_scope(&self, model: &Ty, query: Ty, name: &str, targets: &mut Targets<'v>) -> bool {
        let Some(instance) = self.view.model_class(model) else {
            targets.add(Others::Unknown);
            return true;
        };
        let find = |name: &str| self.view.of_project(&instance, Space::Method, name);
        let found = find(&format!("scope{name}"));
        let found = found.or_else(|| find(name).filter(|found| found.member.facts.is_scope));
        if let Some(mut found) = found {
            found.way = Way::Scope;
            targets.found.push((found, query));
            return true;
        }
        // `->whereName('...')`
        let rest = name.strip_prefix("where").unwrap_or_default();
        if rest.starts_with(|first: char| first.is_ascii_uppercase()) {
            targets.known.push(query);
            return true;
        }
        if instance.class.origin != Origin::Project {
            targets.add(Others::Unknown);
            return true;
        }
        false
    }

    /// Supply the model binding for a scope's unparameterized query argument.
    pub(crate) fn scoped_query(&self, found: &Found<'v>, declared: &Ty) -> Option<Ty> {
        let member = &found.member.facts;
        let is_scope = member.is_scope
            || member
                .text
                .strip_prefix("scope")
                .is_some_and(|name| name.starts_with(|first: char| first.is_ascii_uppercase()));
        let is_open = declared.is_unknown() || *declared == Ty::class(class_name(BUILDER));
        if !is_scope || !is_open || !self.has_laravel() {
            return None;
        }
        let model = Ty::class(found.of.own);
        self.view.model_class(&model)?;
        match self.view.related(Related::Builder, &model) {
            Ty::Unknown => None,
            query => Some(query),
        }
    }

    /// Try accessors, casts and relations in order. Database-only columns stay unresolved.
    fn add_attribute(
        &self,
        object: &Ty,
        instance: &Instance<'v>,
        name: &str,
        targets: &mut Targets<'v>,
    ) {
        if instance.class.origin != Origin::Project {
            return targets.add(Others::Model);
        }
        let find = |name: &str| self.view.of_project(instance, Space::Method, name);
        let plain = name.replace('_', "");
        let value = find(&format!("get{plain}Attribute")).map(|found| (found, Way::Value));
        let value = value.or_else(|| {
            let found = find(&plain)?;
            let native = found.member.facts.signature.native.as_ref();
            let is_attribute = native == Some(&Ty::class(class_name(ATTRIBUTE)));
            is_attribute.then_some((found, Way::Attribute))
        });
        if let Some((mut found, way)) = value {
            found.way = way;
            return targets.found.push((found, object.clone()));
        }
        if let Some(ty) = self.cast(instance, name) {
            return targets.known.push(ty);
        }
        let Some(mut found) = find(name).filter(|found| !found.member.facts.is_static) else {
            return targets.add(Others::Partly);
        };
        let relation = self.type_through(&found, object, false);
        let relation = relation.map_or(Ty::Unknown, |ty| self.settled_for(&ty, object));
        let mut parts = relation.alternatives().iter();
        let is_relation = parts.any(|part| {
            matches!(part, Ty::Class((name, _)) if self.is_a(*name, class_name(RELATION)) == Some(true))
        });
        match is_relation {
            true => {
                found.way = Way::Relation;
                targets.found.push((found, object.clone()));
            }
            false if relation.is_unknown() => targets.add(Others::Unknown),
            false => targets.add(Others::Partly),
        }
    }

    /// Resolve column casts declared in `$casts` or `casts()`.
    fn cast(&self, instance: &Instance<'v>, name: &str) -> Option<Ty> {
        let method = self.view.of_project(instance, Space::Method, "casts");
        let method = method.and_then(|found| match &found.member.facts.signature.chains[..] {
            [chain] if chain.calls.is_empty() => Some(&chain.start),
            _ => None,
        });
        let property = self.view.of_project(instance, Space::Property, "casts");
        let property = property.and_then(|found| found.member.facts.signature.default.as_ref());
        let name = Name::of(name);
        let cast = [method, property].into_iter().flatten().find_map(|casts| {
            let Ty::Shape(casts) = casts else { return None };
            let mut casts = casts.iter().take_while(|_| self.view.budget.spend(1));
            casts.find(|(known, _)| *known == name)
        });
        let (_, cast) = cast?;
        let Some(class) = named_by(cast) else {
            return Some(cast.clone());
        };
        let Choice::One(entry) = self.view.class(class) else {
            return Some(Ty::Unknown);
        };
        if entry.header.kind == ClassKind::Enum {
            return Some(Ty::class(class));
        }
        let own = Instance::itself(entry);
        let get = self.view.of_project(&own, Space::Method, "get");
        let ty = get.and_then(|get| self.type_through(&get, &Ty::class(class), false));
        Some(ty.map_or(Ty::Unknown, |ty| self.settled_for(&ty, &Ty::class(class))))
    }

    fn settled_for(&self, ty: &Ty, object: &Ty) -> Ty {
        let nothing = |_| Passed::Unknown;
        self.settle(ty, object, &Vec::new(), &Vec::new(), &nothing)
    }

    /// Extract the readable property type from an `Attribute` or relation's generic bindings.
    pub(crate) fn part_of(&self, ty: &Ty, object: &Ty, way: Way) -> Option<Ty> {
        let (class, position) = match way {
            Way::Attribute => (ATTRIBUTE, 0),
            Way::Relation => (RELATION, 2),
            _ => return None,
        };
        let ty = self.settled_for(ty, object);
        let parts = ty.alternatives().iter().filter_map(|part| {
            let bindings = self.bindings_as(part, class_name(class))?;
            Some(bindings.get(position)?.1.clone())
        });
        match Ty::union(parts) {
            Ty::Never => None,
            ty => Some(self.settled_for(&ty, object)),
        }
    }

    /// A virtual `@method static Builder active()` returns the current model's builder.
    pub(crate) fn described(&self, found: &Found<'v>, object: &Ty, ty: Ty) -> Ty {
        let is_builder = |ty: &Ty| *ty == Ty::class(class_name(BUILDER));
        let has_builder = ty.alternatives().iter().any(is_builder);
        if !found.member.facts.is_doc || !has_builder || self.view.model_class(object).is_none() {
            return ty;
        }
        let parts = ty.alternatives().iter();
        Ty::union(parts.map(|part| match is_builder(part) {
            true => self.view.related(Related::Builder, object),
            false => part.clone(),
        }))
    }

    /// Refine incomplete return declarations from bounded chains of method calls.
    pub(crate) fn chained(
        &self,
        found: &Found<'v>,
        object: &Ty,
        declared: Option<&Ty>,
    ) -> Option<Ty> {
        let chains = &found.member.facts.signature.chains;
        let declared = declared.filter(|declared| !declared.is_unknown());
        let is_exact = matches!(declared, Some(Ty::Static(parts)) if parts.is_empty());
        if chains.is_empty() || is_exact || self.chained.get() == MAX_CHAINED {
            return None;
        }
        let is_factory = || match object {
            Ty::Class((name, _)) => self.is_a(*name, class_name(FACTORY)) == Some(true),
            _ => false,
        };
        if declared.is_some_and(|declared| !is_vague(declared) && !is_factory()) {
            return None;
        }
        self.chained.set(self.chained.get() + 1);
        let types = chains.iter().map(|chain| {
            let start = self.view.fill(&chain.start, &found.of);
            let mut ty = self.settled_for(&start, object);
            for call in &chain.calls {
                if ty.is_unknown() {
                    break;
                }
                ty = self.call(&ty, &call.method, &call.arguments, found.of.own);
            }
            ty
        });
        let ty = Ty::union(types);
        self.chained.set(self.chained.get() - 1);
        let extends = |name: Name, declared: &Ty| match declared {
            Ty::Class((declared, _)) => self.is_a(name, *declared) == Some(true),
            _ => false,
        };
        let fits = |part: &Ty| match part {
            Ty::Class((name, _)) => declared.is_none_or(|declared| {
                let mut parts = declared.alternatives().iter();
                parts.any(|declared| extends(*name, declared))
            }),
            Ty::Unknown => false,
            _ => true,
        };
        ty.alternatives().iter().all(fits).then_some(ty)
    }
}
