//! Types with symbols instead of names, and how they are made from what the code writes.

use std::sync::Arc;

use frigg_scip::{Budget, Key, Name, written};
use rustc_hash::FxHashMap;

/// What a part of a type costs, because of the memory that it needs: every value can have a type of
/// its own until its file is done.
pub(crate) const PART: usize = 32;

use crate::facts::{Annotation, Ident, Rest, TypeCode, TypeKind, WhereCode};

written! {
    /// Something that is declared.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Id {
        Key(Key),
        /// Something that only its file knows, with a number.
        Local(u32),
        /// A field or a tag of a type that comes with Roc.
        Outside,
        /// A name in the code that made the type, by the number of its [`crate::solve::Site`].
        Site(u32),
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum Ty {
        Unknown,
        /// Declared by a package that is not in the repository.
        Outside,
        /// Found out while a file is read. The number is one of [`crate::solve::Table`].
        Open(u32),
        /// A variable of an annotation. Every use of the value can mean something else with it.
        Variable(Name),
        /// A variable of the annotation that the code belongs to, by its number in the file. Nobody
        /// knows more about it there.
        Rigid(u32),
        Named { id: Id, arguments: Arc<[Ty]> },
        Record(Arc<Fields>),
        Tags(Arc<Tags>),
        Tuple(Arc<[Ty]>),
        Function(Arc<Signature>),
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Signature {
        pub parameters: Vec<Ty>,
        pub result: Ty,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Fields {
        /// Sorted by name.
        pub fields: Vec<Field>,
        pub rest: Rest,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Field {
        pub name: Name,
        /// Where it is declared, if that is in a type with a name.
        pub id: Option<Id>,
        pub is_optional: bool,
        pub ty: Ty,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Tags {
        /// Sorted by name.
        pub tags: Vec<Tag>,
        pub rest: Rest,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Tag {
        pub name: Name,
        pub id: Option<Id>,
        pub values: Vec<Ty>,
    }

    /// A method that a variable of an annotation has to have.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Required {
        pub variable: Name,
        pub method: Name,
        /// Where it is written. Another file sees none if that is inside of an annotation.
        pub id: Option<Id>,
        pub ty: Ty,
    }

    /// The type of a value. Every use can put other types in the place of the variables.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Scheme {
        pub ty: Ty,
        pub required: Arc<[Required]>,
    }

    /// What the declaration of a type says.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Definition {
        pub parameters: Arc<[Name]>,
        pub kind: TypeKind,
        pub backing: Ty,
        /// The file that sees what is in an opaque type.
        pub file: Name,
        /// Whether the compiler brings it along.
        pub is_builtin: bool,
    }

    /// What a `where` with a name stands for.
    #[derive(Debug, Clone, PartialEq)]
    pub struct WhereSet {
        pub key: Key,
        pub variable: Name,
        pub parameters: Arc<[Name]>,
        pub required: Arc<[Required]>,
    }
}

/// What comes in the place of parts of a type. `None` leaves them as they are.
pub(crate) trait Change {
    /// For a variable or an open type.
    fn leaf(&mut self, ty: &Ty) -> Option<Ty>;

    /// For the declaration of a field or a tag.
    fn id(&mut self, id: Id) -> Option<Id>;
}

/// Changes only variables and open types.
struct Leaves<'a>(&'a mut dyn FnMut(&Ty) -> Option<Ty>);

impl Change for Leaves<'_> {
    fn leaf(&mut self, ty: &Ty) -> Option<Ty> {
        (self.0)(ty)
    }

    fn id(&mut self, _: Id) -> Option<Id> {
        None
    }
}

impl Ty {
    pub(crate) fn function(parameters: Vec<Ty>, result: Ty) -> Self {
        Self::Function(Arc::new(Signature { parameters, result }))
    }

    pub(crate) fn record(mut fields: Vec<Field>, rest: Rest) -> Self {
        fields.sort_by_key(|field| field.name);
        Self::Record(Arc::new(Fields { fields, rest }))
    }

    pub(crate) fn tags(mut tags: Vec<Tag>, rest: Rest) -> Self {
        tags.sort_by_key(|tag| tag.name);
        Self::Tags(Arc::new(Tags { tags, rest }))
    }

    /// The type with other types in the place of its parts, as `change` says for the variables and
    /// open types in it. What stays the same is shared.
    pub(crate) fn map(&self, budget: &Budget, change: &mut dyn FnMut(&Ty) -> Option<Ty>) -> Ty {
        self.map_all(budget, &mut Leaves(change))
    }

    pub(crate) fn map_all(&self, budget: &Budget, change: &mut dyn Change) -> Ty {
        self.changed(budget, change).unwrap_or_else(|| self.clone())
    }

    fn changed(&self, budget: &Budget, change: &mut dyn Change) -> Option<Ty> {
        let changed = budget.deeper(|| self.changed_parts(budget, change));
        changed.unwrap_or(Some(Self::Unknown))
    }

    fn changed_parts(&self, budget: &Budget, change: &mut dyn Change) -> Option<Ty> {
        let mut all =
            |types: &[Ty]| changed_all(types, budget, &mut |ty| ty.changed(budget, change));
        Some(match self {
            Self::Unknown | Self::Outside | Self::Rigid(_) => return None,
            Self::Open(_) | Self::Variable(_) => return change.leaf(self),
            Self::Named { id, arguments } => Self::Named {
                id: *id,
                arguments: all(arguments)?.into(),
            },
            Self::Tuple(parts) => Self::Tuple(all(parts)?.into()),
            Self::Record(record) => {
                let fields = changed_all(&record.fields, budget, &mut |field| {
                    let id = field.id.and_then(|id| change.id(id));
                    let ty = field.ty.changed(budget, change);
                    (id.is_some() || ty.is_some()).then(|| Field {
                        name: field.name,
                        id: id.or(field.id),
                        is_optional: field.is_optional,
                        ty: ty.unwrap_or_else(|| field.ty.clone()),
                    })
                });
                Self::Record(Arc::new(Fields {
                    fields: fields?,
                    rest: record.rest,
                }))
            }
            Self::Tags(union) => {
                let tags = changed_all(&union.tags, budget, &mut |tag| {
                    let id = tag.id.and_then(|id| change.id(id));
                    let values = &tag.values;
                    let changed = changed_all(values, budget, &mut |ty| ty.changed(budget, change));
                    (id.is_some() || changed.is_some()).then(|| Tag {
                        name: tag.name,
                        id: id.or(tag.id),
                        values: changed.unwrap_or_else(|| values.clone()),
                    })
                });
                Self::Tags(Arc::new(Tags {
                    tags: tags?,
                    rest: union.rest,
                }))
            }
            Self::Function(signature) => {
                let parameters = all(&signature.parameters);
                let result = signature.result.changed(budget, change);
                if parameters.is_none() && result.is_none() {
                    return None;
                }
                Self::function(
                    parameters.unwrap_or_else(|| signature.parameters.clone()),
                    result.unwrap_or_else(|| signature.result.clone()),
                )
            }
        })
    }

    /// The type with values in the place of its variables. A variable without one is not known.
    pub(crate) fn with(&self, values: &Values, budget: &Budget) -> Ty {
        self.map(budget, &mut |ty| match ty {
            Self::Variable(name) => Some(values.get(name).cloned().unwrap_or(Self::Unknown)),
            _ => None,
        })
    }
}

impl Scheme {
    /// A type whose variables need no methods.
    pub(crate) fn of(ty: Ty) -> Self {
        Self {
            ty,
            required: Arc::default(),
        }
    }

    pub(crate) fn unknown() -> Self {
        Self::of(Ty::Unknown)
    }
}

/// The list with other things in the place of some. `None` if all stay the same.
fn changed_all<T: Clone>(
    all: &[T],
    budget: &Budget,
    change: &mut dyn FnMut(&T) -> Option<T>,
) -> Option<Vec<T>> {
    let (first, new) = all
        .iter()
        .enumerate()
        .find_map(|(at, one)| Some((at, change(one)?)))?;
    if !budget.spend(PART * all.len()) {
        return None;
    }
    let mut changed = Vec::with_capacity(all.len());
    changed.extend_from_slice(&all[..first]);
    changed.push(new);
    let others = all[first + 1..].iter();
    changed.extend(others.map(|one| change(one).unwrap_or_else(|| one.clone())));
    Some(changed)
}

/// What stands for some variables.
pub(crate) type Values = FxHashMap<Name, Ty>;

pub(crate) fn values(parameters: &[Name], arguments: &[Ty], budget: &Budget) -> Values {
    if !budget.spend(parameters.len()) {
        return Values::default();
    }
    let values = parameters.iter().copied().zip(arguments.iter().cloned());
    values.collect()
}

impl Definition {
    /// What is in the type, as another type.
    pub(crate) fn backing(&self, arguments: &[Ty], budget: &Budget) -> Ty {
        match self.parameters.is_empty() {
            true => self.backing.clone(),
            false => {
                let values = values(&self.parameters, arguments, budget);
                self.backing.with(&values, budget)
            }
        }
    }
}

/// Knows what the names of types mean at some place.
pub(crate) trait Scope {
    fn budget(&self) -> &Budget;

    /// What a field, a tag or a required method in a type is known as.
    fn id(&self, ident: &Ident) -> Option<Id>;

    /// The type with this name.
    fn named(&self, path: &[Name], arguments: Vec<Ty>) -> Ty;

    /// The `where` with this name. `None` if nobody knows it.
    fn where_set(&self, path: &[Name]) -> Option<WhereSet>;

    fn ty(&self, code: &TypeCode) -> Ty {
        let read = self.budget().deeper(|| {
            let parts = match code {
                TypeCode::Any | TypeCode::Variable(_) => 0,
                TypeCode::Named { arguments, .. } => arguments.len(),
                TypeCode::Tuple(parts) => parts.len(),
                TypeCode::Function { parameters, .. } => 1 + parameters.len(),
                TypeCode::Record { fields, .. } => fields.len(),
                TypeCode::Tags { tags, .. } => tags.len(),
            };
            let is_counted = self.budget().spend(PART * parts);
            is_counted.then(|| self.read(code))
        });
        read.flatten().unwrap_or(Ty::Unknown)
    }

    fn all(&self, codes: &[TypeCode]) -> Vec<Ty> {
        codes.iter().map(|code| self.ty(code)).collect()
    }

    fn read(&self, code: &TypeCode) -> Ty {
        match code {
            TypeCode::Any => Ty::Unknown,
            TypeCode::Variable(name) => Ty::Variable(*name),
            TypeCode::Named { path, arguments } => self.named(path, self.all(arguments)),
            TypeCode::Tuple(parts) => Ty::Tuple(self.all(parts).into()),
            TypeCode::Function { parameters, result } => {
                Ty::function(self.all(parameters), self.ty(result))
            }
            TypeCode::Record { fields, rest } => {
                let fields = fields.iter().map(|field| Field {
                    name: field.name.name(),
                    id: self.id(&field.name),
                    is_optional: field.is_optional,
                    ty: self.ty(&field.ty),
                });
                Ty::record(fields.collect(), *rest)
            }
            TypeCode::Tags { tags, rest } => {
                let tags = tags.iter().map(|tag| Tag {
                    name: tag.name.name(),
                    id: self.id(&tag.name),
                    values: self.all(&tag.values),
                });
                Ty::tags(tags.collect(), *rest)
            }
        }
    }

    /// What a `where` asks for, as far as it is known.
    fn required(&self, wheres: &[WhereCode]) -> Vec<Required> {
        let mut found = Vec::new();
        if !self.budget().spend(PART * wheres.len()) {
            return found;
        }
        for code in wheres {
            match code {
                WhereCode::Method { variable, name, ty } => found.push(Required {
                    variable: *variable,
                    method: name.name(),
                    id: self.id(name),
                    ty: self.ty(ty),
                }),
                WhereCode::Alias {
                    variable,
                    path,
                    arguments,
                } => {
                    let set = self.where_set(path);
                    let Some(set) =
                        set.filter(|set| self.budget().spend(3 * PART * set.required.len()))
                    else {
                        continue;
                    };
                    let mut values = values(&set.parameters, &self.all(arguments), self.budget());
                    values.insert(set.variable, Ty::Variable(*variable));
                    for required in set.required.iter() {
                        let Some(Ty::Variable(variable)) = values.get(&required.variable) else {
                            continue;
                        };
                        found.push(Required {
                            variable: *variable,
                            ty: required.ty.with(&values, self.budget()),
                            ..*required
                        });
                    }
                }
            }
        }
        found
    }

    fn scheme(&self, annotation: &Annotation) -> Scheme {
        Scheme {
            ty: self.ty(&annotation.ty),
            required: self.required(&annotation.wheres).into(),
        }
    }
}
