//! Per-file declaration facts for cross-file PHP resolution. Qualified names omit the leading `\`.

use frigg_scip::{Name, stored};

use crate::composer::Manifest;
use crate::project::Global;
use crate::templates::Setup;
use crate::types::{MAX_TEMPLATES, Ty, class_name};

stored! {
    #[derive(Debug)]
    pub enum Facts {
        Manifest(Manifest),
        Code(Code),
    }

    #[derive(Debug, Default)]
    pub struct Code {
        pub classes: Vec<Class>,
        pub functions: Vec<Function>,
        pub constants: Vec<Constant>,
        /// `class_alias` bindings; `None` indicates an uncertain target or registration.
        pub aliases: Vec<(Name, Option<Name>)>,
        /// Names recovered from incomplete class and function declarations.
        pub broken: Vec<(Global, Name)>,
        pub setups: Vec<Setup>,
        /// Named class and logical view returned by its public `render` method.
        pub renders: Vec<(Name, Name)>,
        /// Literal names registered with `Blade::directive`.
        pub directives: Vec<Box<str>>,
        /// Runtime method registrations such as `Str::macro('initials', ...)`.
        pub macros: Vec<Name>,
    }

    /// Availability when the file executes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Declares {
        Always,
        /// Conditional declaration, e.g. `if (!class_exists(...))`.
        Sometimes,
        /// Tool-only declaration behind `if (false)`.
        Never,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ClassKind { Class, Interface, Trait, Enum }

    #[derive(Debug)]
    pub struct Class {
        /// Empty for anonymous classes.
        pub text: Box<str>,
        pub declares: Declares,
        pub header: Header,
        pub members: Vec<Member>,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Header {
        /// Anonymous class identities combine file path and ordinal.
        pub name: Name,
        pub kind: ClassKind,
        pub templates: Vec<Template>,
        /// `extends` targets, including multiple parents for interfaces.
        pub parents: Vec<Ty>,
        /// The direct parent resolves to `Filament\…`, even without a vendor declaration.
        pub has_filament_parent: bool,
        pub interfaces: Vec<Ty>,
        pub traits: Vec<Ty>,
        pub rules: Vec<TraitRule>,
        /// Attribute and class argument pairs, e.g. `#[UseFactory(PostFactory::class)]`.
        pub attributes: Vec<(Name, Name)>,
        pub mixins: Vec<Ty>,
        pub has_doc_members: bool,
        /// Parser recovery may have omitted additional members.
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
        /// Optional visibility override for the alias or original method.
        pub visibility: Option<Visibility>,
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
        /// Interface methods do not count as abstract here.
        pub is_abstract: bool,
        /// Declared only in the class docblock.
        pub is_doc: bool,
        pub is_case: bool,
        /// Laravel query scope declared with `#[Scope]`.
        pub is_scope: bool,
        pub signature: Signature,
    }

    #[derive(Debug, Default)]
    pub struct Signature {
        pub native: Option<Ty>,
        pub doc: Option<Ty>,
        /// Body-inferred return type when no return type is declared.
        pub inferred: Option<Ty>,
        /// Retain call chains for inference only when every return can be represented.
        pub chains: Vec<Chain>,
        /// A property's default class or an Eloquent model's `$casts` mapping.
        pub default: Option<Ty>,
        pub gives_this: bool,
        /// Methods on `$this` whose results are forwarded by `__call`.
        pub passes_on: Vec<Name>,
        pub templates: Vec<Template>,
        pub parameters: Vec<Parameter>,
    }

    /// A returned call chain such as `$this->hasMany(Post::class)->latest()`.
    /// An empty chain carries only its starting value.
    #[derive(Debug)]
    pub struct Chain {
        /// Static calls use an instance of the named class as the initial receiver.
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
        pub default: Option<Ty>,
        /// Distinguishes a literal `null` default from other scalar defaults.
        pub is_null: bool,
        pub closure_this: Option<Ty>,
        /// The constructor parameter itself declares a property.
        pub is_promoted: bool,
        pub is_variadic: bool,
        pub is_reference: bool,
    }

    #[derive(Debug)]
    pub struct Function {
        pub text: Box<str>,
        pub declares: Declares,
        pub signature: Signature,
    }

    #[derive(Debug)]
    pub struct Constant {
        pub text: Box<str>,
        pub declares: Declares,
        pub ty: Option<Ty>,
    }
}

impl Parameter {
    pub(crate) fn work(&self) -> usize {
        let types = [&self.native, &self.doc].into_iter().flatten();
        4 + types.map(Ty::work).sum::<usize>()
    }
}

impl Member {
    pub(crate) fn is_private(&self) -> bool {
        self.visibility == Visibility::Private
    }

    /// Trait adaptations can change the visibility at the point of dispatch.
    pub(crate) fn is_action(&self, visibility: Visibility) -> bool {
        self.space == Space::Method
            && visibility == Visibility::Public
            && !self.is_static
            && !self.is_doc
            && !self.is_abstract
            && !self.text.starts_with("__")
            && !self.text.eq_ignore_ascii_case("render")
    }
}

impl Space {
    /// PHP folds case for methods but not properties or class constants.
    pub(crate) fn name(self, text: &str) -> Name {
        match self {
            Self::Method => class_name(text),
            Self::Property | Self::Constant => Name::of(text),
        }
    }
}

/// Global constants preserve case in the final segment only.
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
    /// Reapply lowering limits to untrusted serialized facts before copying types and templates.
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
