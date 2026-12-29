//! What a file declares, as far as other files can want to know it.

use frigg_scip::{Name, stored};

use crate::composer::Manifest;
use crate::project::Global;
use crate::templates::Setup;
use crate::types::{MAX_TEMPLATES, Ty, class_name};

stored! {
    #[derive(Debug)]
    pub enum Facts {
        /// A `composer.json`.
        Manifest(Manifest),
        Code(Code),
    }

    #[derive(Debug, Default)]
    pub struct Code {
        pub classes: Vec<Class>,
        pub functions: Vec<Function>,
        pub constants: Vec<Constant>,
        /// Second names of classes, from `class_alias`. If it is not certain that a class gets the
        /// name, or which one it is, it is missing.
        pub aliases: Vec<(Name, Option<Name>)>,
        /// Classes and functions of which only the beginning could be read.
        pub broken: Vec<(Global, Name)>,
        /// What it says about the names of templates.
        pub setups: Vec<Setup>,
        /// Methods that it gives to a class while it runs, as `Str::macro('initials', ...)` does.
        pub macros: Vec<Name>,
    }

    /// Whether running the file declares something.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Declares {
        Always,
        /// It depends on a condition, such as `if (!class_exists(...))`.
        Sometimes,
        /// It is behind `if (false)`, where only tools find it.
        Never,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ClassKind { Class, Interface, Trait, Enum }

    #[derive(Debug)]
    pub struct Class {
        /// The full name without a `\` in front, or nothing for a class without a name.
        pub text: Box<str>,
        pub declares: Declares,
        pub header: Header,
        pub members: Vec<Member>,
    }

    /// What a class says about itself, apart from its members.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Header {
        /// Classes without a name have the path of their file and a number here.
        pub name: Name,
        pub kind: ClassKind,
        pub templates: Vec<Template>,
        /// The class that this one extends, or the interfaces that an interface extends.
        pub parents: Vec<Ty>,
        pub interfaces: Vec<Ty>,
        pub traits: Vec<Ty>,
        pub rules: Vec<TraitRule>,
        /// Attributes that say a class, as in `#[UseFactory(PostFactory::class)]`, with that class.
        pub attributes: Vec<(Name, Name)>,
        pub mixins: Vec<Ty>,
        /// Whether the comment of the class declares members.
        pub has_doc_members: bool,
        /// Whether some of its text could not be read, so that it can have more members.
        pub is_broken: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Template {
        pub name: Name,
        pub bound: Option<Ty>,
    }

    /// `Trait::method insteadof Others` or `method as alias`.
    #[derive(Debug, PartialEq, Eq)]
    pub struct TraitRule {
        pub of: Option<Name>,
        pub method: Name,
        pub alias: Option<Name>,
        /// Who can use the method, if the class changes that for the alias or for the method itself.
        pub visibility: Option<Visibility>,
        /// The traits whose method is not used.
        pub instead_of: Vec<Name>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum Space { Method, Property, Constant }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Visibility { Public, Protected, Private }

    #[derive(Debug)]
    pub struct Member {
        pub space: Space,
        /// Properties have no `$`.
        pub text: Box<str>,
        pub is_static: bool,
        pub visibility: Visibility,
        /// Whether a method has no code. Those of interfaces do not count as abstract here.
        pub is_abstract: bool,
        /// Whether only the comment of the class declares it.
        pub is_doc: bool,
        /// Whether it is a case of an enum.
        pub is_case: bool,
        /// Whether it has the attribute `Scope` of Laravel.
        pub is_scope: bool,
        pub signature: Signature,
    }

    /// The types of a function, property or constant.
    #[derive(Debug, Default)]
    pub struct Signature {
        pub native: Option<Ty>,
        pub doc: Option<Ty>,
        /// What the code of a function returns if nothing declares it.
        pub inferred: Option<Ty>,
        /// The calls whose results the code of a method returns, if it returns nothing else. Only
        /// where the declaration leaves something open.
        pub chains: Vec<Chain>,
        /// The class that a property names if nothing assigns it, or what `$casts` of a model says.
        pub default: Option<Ty>,
        /// Whether the code of a method can return `$this`.
        pub gives_this: bool,
        /// The methods of `$this` whose results `__call` returns.
        pub passes_on: Vec<Name>,
        pub templates: Vec<Template>,
        pub parameters: Vec<Parameter>,
    }

    /// Calls one after the other, as in `$this->hasMany(Post::class)->latest()`. Without a call, it
    /// is a value that the code spells out.
    #[derive(Debug)]
    pub struct Chain {
        /// What the first call belongs to. For `Name::call()` it is an object of the class.
        pub start: Ty,
        pub calls: Vec<Call>,
    }

    #[derive(Debug)]
    pub struct Call {
        pub method: Box<str>,
        pub arguments: Vec<(Option<Name>, Ty)>,
    }

    #[derive(Debug)]
    pub struct Parameter {
        pub name: Name,
        pub native: Option<Ty>,
        pub doc: Option<Ty>,
        /// The type of the default value.
        pub default: Option<Ty>,
        /// Whether that is `null`.
        pub is_null: bool,
        pub closure_this: Option<Ty>,
        pub is_variadic: bool,
        pub is_reference: bool,
    }

    #[derive(Debug)]
    pub struct Function {
        /// The full name without a `\` in front.
        pub text: Box<str>,
        pub declares: Declares,
        pub signature: Signature,
    }

    #[derive(Debug)]
    pub struct Constant {
        /// The full name without a `\` in front.
        pub text: Box<str>,
        pub declares: Declares,
        pub ty: Option<Ty>,
    }
}

impl Parameter {
    /// What it takes to copy its types.
    pub(crate) fn work(&self) -> usize {
        let types = [&self.native, &self.doc].into_iter().flatten();
        4 + types.map(Ty::work).sum::<usize>()
    }
}

impl Member {
    /// Whether no other class knows the member, not even one that extends this one.
    pub(crate) fn is_private(&self) -> bool {
        self.visibility == Visibility::Private
    }
}

impl Space {
    /// The name of a member. PHP tells upper and lower case apart for properties and constants.
    pub(crate) fn name(self, text: &str) -> Name {
        match self {
            Self::Method => class_name(text),
            Self::Property | Self::Constant => Name::of(text),
        }
    }
}

/// The name of a constant that belongs to no class. Only its namespace ignores the case.
pub(crate) fn constant_name(text: &str) -> Name {
    match text.rfind('\\') {
        Some(at) => Name::of(&(text[..at].to_ascii_lowercase() + &text[at..])),
        None => Name::of(text),
    }
}

impl Signature {
    fn types(&mut self) -> impl Iterator<Item = &mut Ty> {
        self.templates.truncate(MAX_TEMPLATES);
        let templates = self.templates.iter_mut();
        let own = [
            &mut self.native,
            &mut self.doc,
            &mut self.inferred,
            &mut self.default,
        ];
        let chains = self.chains.iter_mut().flat_map(|chain| {
            let arguments = chain.calls.iter_mut().flat_map(|call| &mut call.arguments);
            std::iter::once(&mut chain.start).chain(arguments.map(|(_, ty)| ty))
        });
        let parameters = self.parameters.iter_mut().flat_map(|parameter| {
            let Parameter {
                native,
                doc,
                default,
                closure_this,
                ..
            } = parameter;
            [native, doc, default, closure_this]
        });
        let bounds = templates.map(|template| &mut template.bound);
        let own = own.into_iter().chain(parameters).chain(bounds);
        own.flatten().chain(chains)
    }
}

impl Code {
    /// Forgets types that are too large, and type parameters if there are too many. Lowering makes
    /// none, but a state that somebody forged can have them, and both are copied without counting
    /// their parts.
    pub(crate) fn limit_types(&mut self) {
        let limit = |ty: &mut Ty| {
            if !ty.is_small() {
                *ty = Ty::Unknown;
            }
        };
        for class in &mut self.classes {
            let Header {
                templates,
                parents,
                interfaces,
                traits,
                mixins,
                ..
            } = &mut class.header;
            templates.truncate(MAX_TEMPLATES);
            let bounds = templates
                .iter_mut()
                .filter_map(|template| template.bound.as_mut());
            bounds.for_each(limit);
            let lists = [parents, interfaces, traits, mixins];
            lists.into_iter().flatten().for_each(limit);
            let signatures = class.members.iter_mut().map(|member| &mut member.signature);
            signatures.flat_map(Signature::types).for_each(limit);
        }
        let functions = self.functions.iter_mut();
        functions
            .flat_map(|function| function.signature.types())
            .for_each(limit);
        self.constants
            .iter_mut()
            .filter_map(|constant| constant.ty.as_mut())
            .for_each(limit);
    }
}
