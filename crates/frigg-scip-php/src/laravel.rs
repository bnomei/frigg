//! What Laravel does with names that no class declares, and which classes of a project belong
//! together.
//!
//! Laravel hands names on: a model answers for its queries, a query for the scopes of the model, and
//! a property of a model can stand for one of its methods. A model finds its factory, its builder
//! and its collection by what the project says, or by their names. `std/laravel.php` has the types
//! for that, and this module says what they mean. What a project can change in a way that its code
//! does not show stays open.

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
/// What `$collection->each->name()` and `tap($object)->name()` go through.
const EACH: &str = "Illuminate\\Support\\HigherOrderCollectionProxy";
const TAP: &str = "Illuminate\\Support\\HigherOrderTapProxy";
/// What `optional($object)->name()` goes through.
const OPTIONAL: &str = "Illuminate\\Support\\Optional";

/// The model for who is logged in if no `config/auth.php` says another one.
const USER: &str = "App\\Models\\User";

/// What it takes to find something for a class, in steps of the budget.
const RELATED: usize = 32;

/// How many methods are asked for what the code of others returns.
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

/// Other classes of Laravel whose name alone says too little about an object.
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

/// Whether a type is a relation between two models.
pub(crate) fn is_relation(ty: &Ty) -> bool {
    matches!(ty, Ty::Class((name, _)) if RELATIONS.contains(name))
}

/// Whether a type names a class of Laravel, but not for which model it is.
pub(crate) fn is_vague(ty: &Ty) -> bool {
    let mut parts = ty.alternatives().iter();
    parts.any(|ty| match ty {
        Ty::Class((name, parts)) if parts.is_empty() => {
            VAGUE.contains(name) || RELATIONS.contains(name)
        }
        _ => false,
    })
}

/// The methods of a model that make a relation.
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

/// The other name that Laravel or Livewire knows a method by: `active()` for `scopeActive()`, and a
/// property for an accessor or a relation, as `full_name` for `getFullNameAttribute()`.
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

/// The name of all properties that an accessor or a relation is for. No real property has it.
pub(crate) fn accessor(property: &str) -> Name {
    class_name(&format!("->{}", as_method(property)))
}

/// How the method behind a property is called: `fullName()` for `full_name`.
pub(crate) fn as_method(property: &str) -> Cow<'_, str> {
    match property.trim_start_matches('_').contains('_') {
        true => property.replace('_', "").into(),
        false => property.into(),
    }
}

/// The ways to say which class a model uses.
struct Said {
    method: &'static str,
    property: &'static str,
    attribute: &'static str,
    /// The trait that a comment can say it for.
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

/// The object of a class that a value names.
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
    /// The object behind another one, as the comment of its class says it.
    pub(crate) fn behind(&self, mixin: &Ty, instance: &Instance<'v>) -> Ty {
        let mixin = self.fill(mixin, &instance.meaning).without_null();
        let Ty::Related((kind, of)) = &mixin else {
            return mixin;
        };
        let object = instance.object();
        let of = of.map(&mut |part| matches!(part, Ty::Static(_)).then(|| object.clone()));
        self.related(*kind, &of)
    }

    /// What Laravel finds for a class.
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

    /// A factory with its model, and with whether it makes several objects. For this, an array
    /// stands for several. A factory whose type does not say it can do both.
    fn counted(&self, factory: &Ty, count: Ty) -> Ty {
        match factory {
            Ty::Class((name, _)) => Ty::Class((*name, vec![self.model(factory), count])),
            _ => Ty::Unknown,
        }
    }

    /// The class of a model, which can be one of several that an object has.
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

    /// The class that a model says it uses. `Unclear` if it says one that nobody can read.
    fn said(&self, model: &Instance<'v>, said: &Said) -> Choice<Name> {
        if let Some(found) = self.of_project(model, Space::Method, said.method) {
            let signature = &found.member.facts.signature;
            let start = match &signature.chains[..] {
                // `PostFactory::new()` gives an object of the class.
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

    /// A member that the project declares for a class. Laravel also uses those that are protected.
    fn of_project(&self, instance: &Instance<'v>, space: Space, name: &str) -> Option<Found<'v>> {
        let found = self.found(instance, space, space.name(name))?;
        let is_usable = found.origin == Origin::Project
            && !found.is_unsure
            && found.visibility != Visibility::Private;
        is_usable.then_some(found)
    }

    /// The builder or the collection for a model, with its type parameters.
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
            // A collection with one type parameter has it for the model.
            true => arguments.into_iter().skip(N - count).collect(),
            false => Vec::new(),
        };
        Ty::Class((class, arguments))
    }

    /// The factory of a model.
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
                // It is somewhere that the repository does not show.
                _ => class_name(FACTORY),
            },
        };
        Ty::Class((class, vec![model.clone(), Ty::Scalar]))
    }

    /// The model of a factory.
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

    /// The factory with the name for a model, or the model with the name for a factory.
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

    /// The model for who is logged in.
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
    /// Whether the project uses Laravel.
    pub(crate) fn has_laravel(&self) -> bool {
        *self
            .has_laravel
            .get_or_init(|| matches!(self.view.class(class_name(MODEL)), Choice::One(_)))
    }

    /// Finds what Laravel does with a name that the class of an object does not have. Returns false
    /// if that is not known.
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
                    // Laravel's own code does not say that a model has the methods of its queries.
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
            // What it gives back is the object itself, or a collection of all results.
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

    /// Adds the scope of a model that a method of a query calls. The call gives the query.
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

    /// The query that a scope gets as its first parameter, if its type leaves the model open.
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

    /// Adds what a model has for a property that no class declares. Usually it is a column of its
    /// table, which nothing in the code says.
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
            // What the method returns is not known.
            false if relation.is_unknown() => targets.add(Others::Unknown),
            false => targets.add(Others::Partly),
        }
    }

    /// What a model turns the value of a column into, as `$casts` or `casts()` says it.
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

    /// What a type means for an object, without anything about a call.
    fn settled_for(&self, ty: &Ty, object: &Ty) -> Ty {
        let nothing = |_| Passed::Unknown;
        self.settle(ty, object, &Vec::new(), &Vec::new(), &nothing)
    }

    /// What one of the type parameters of an attribute or a relation stands for.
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

    /// The type of a member that only a comment declares. `@method static Builder active()` at a
    /// model means the builder for this model.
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

    /// What the code of a method returns, if that says more than the declaration.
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
