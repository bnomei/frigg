//! What a file says, in the same form for Java and Kotlin.
//!
//! Everything is in lists of the file and refers to other parts by number. The numbers can come
//! from a state that anybody wrote, so nothing here relies on them: [`Facts::is_sound`] checks
//! those that lead to declarations, and whoever follows the others counts the steps.

use std::sync::LazyLock;

use frigg_scip::{In, Name, Out, Stored, Written, stored};

/// A range of bytes in a file. Facts have none, because every edit moves something.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub(crate) const NONE: Self = Self { start: 0, end: 0 };

    pub(crate) fn is_none(self) -> bool {
        self.start == self.end
    }
}

impl Written for Span {
    fn write(&self, _: &mut Out) {}
}

impl Stored for Span {
    fn read(_: &mut In<'_>) -> Option<Self> {
        Some(Self::NONE)
    }
}

macro_rules! numbers {
    ($($(#[$doc:meta])* $name:ident,)+) => {
        $($(#[$doc])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u32);

        impl Written for $name {
            fn write(&self, out: &mut Out) {
                self.0.write(out);
            }
        }

        impl Stored for $name {
            fn read(from: &mut In<'_>) -> Option<Self> {
                u32::read(from).map(Self)
            }
        })+
    };
}

numbers! {
    ExprId,
    TypeId,
    ClassIndex,
    MemberIndex,
    /// A set of properties, as bits.
    Flags,
}

macro_rules! places {
    ($($name:ident),+) => {
        $(impl $name {
            pub(crate) fn at(self) -> usize {
                self.0 as usize
            }
        })+
    };
}

places!(ExprId, TypeId, ClassIndex, MemberIndex);

stored! {
    /// A name in the text that refers to something.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Ident {
        pub name: Name,
        pub span: Span,
    }
}

impl Default for Ident {
    fn default() -> Self {
        Self {
            name: Name::of(""),
            span: Span::NONE,
        }
    }
}

/// A name that something is declared with, which symbols repeat.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Word {
    pub name: Name,
    pub text: Box<str>,
    pub span: Span,
}

impl Word {
    pub(crate) fn new(text: &str, span: Span) -> Self {
        Self {
            name: Name::of(text),
            text: text.into(),
            span,
        }
    }
}

impl Default for Word {
    fn default() -> Self {
        Self::new("", Span::NONE)
    }
}

impl Written for Word {
    fn write(&self, out: &mut Out) {
        self.text.write(out);
    }
}

impl Stored for Word {
    fn read(from: &mut In<'_>) -> Option<Self> {
        Box::<str>::read(from).map(|text| Self {
            name: Name::of(&text),
            text,
            span: Span::NONE,
        })
    }
}

/// Where the code of a member starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Body {
    /// Whether it is in [`Facts::code`], because others can see its type.
    pub is_fact: bool,
    pub root: ExprId,
}

/// Of code that no other file can see, only that there is some is a fact.
impl Written for Body {
    fn write(&self, out: &mut Out) {
        self.is_fact.write(out);
        if self.is_fact {
            self.root.write(out);
        }
    }
}

impl Stored for Body {
    fn read(from: &mut In<'_>) -> Option<Self> {
        let is_fact = bool::read(from)?;
        let root = match is_fact {
            true => ExprId::read(from)?,
            false => ExprId::default(),
        };
        Some(Self { is_fact, root })
    }
}

stored! {
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum Language {
        #[default]
        Java,
        Kotlin,
    }
}

impl Flags {
    pub(crate) const STATIC: Self = Self(1);
    /// A method without a body, or an abstract class.
    pub(crate) const ABSTRACT: Self = Self(1 << 1);
    pub(crate) const PRIVATE: Self = Self(1 << 2);
    pub(crate) const OVERRIDE: Self = Self(1 << 3);
    pub(crate) const EXPECT: Self = Self(1 << 4);
    pub(crate) const ACTUAL: Self = Self(1 << 5);

    // Members only.
    /// The last parameter takes any number of values. In Kotlin the parameter says so.
    pub(crate) const VARARGS: Self = Self(1 << 6);
    /// The body has to tell the type.
    pub(crate) const INFERRED: Self = Self(1 << 7);
    pub(crate) const OPERATOR: Self = Self(1 << 8);
    pub(crate) const INFIX: Self = Self(1 << 9);
    pub(crate) const VAR: Self = Self(1 << 10);
    /// A property that `by` hands to another object, or a class that does so with an interface.
    pub(crate) const DELEGATED: Self = Self(1 << 11);
    /// Kotlin code that Java sees as a static method or as a field.
    pub(crate) const JVM_STATIC: Self = Self(1 << 12);
    pub(crate) const JVM_FIELD: Self = Self(1 << 13);
    /// Declared by a parameter of the primary constructor, or by a component of a record.
    pub(crate) const FROM_PARAMETER: Self = Self(1 << 14);
    pub(crate) const PRIMARY: Self = Self(1 << 15);
    /// Kotlin code says that it is `public`. An `override` is only then more than what it overrides.
    pub(crate) const PUBLIC: Self = Self(1 << 26);
    /// It extends something that can be `null`.
    pub(crate) const FOR_NULL: Self = Self(1 << 25);
    /// A property that says itself how to get its value.
    pub(crate) const GETTER: Self = Self(1 << 28);
    /// An `override` that nothing overrides again.
    pub(crate) const FINAL: Self = Self(1 << 29);
    /// Its contract says what the types of its arguments are after a call.
    pub(crate) const CONTRACT: Self = Self(1 << 30);

    /// Kotlin calls it only if nothing else fits, because of `@LowPriorityInOverloadResolution`.
    pub(crate) const LAST: Self = Self(1 << 31);

    // Classes only.
    pub(crate) const INNER: Self = Self(1 << 16);
    pub(crate) const DATA: Self = Self(1 << 17);
    pub(crate) const COMPANION: Self = Self(1 << 18);
    pub(crate) const FUN: Self = Self(1 << 19);
    /// Kotlin code cannot use it, because of `@Deprecated(level = HIDDEN)`.
    pub(crate) const HIDDEN: Self = Self(1 << 21);
    /// Annotated with something that adds members which the text does not show.
    pub(crate) const GENERATED_MEMBERS: Self = Self(1 << 20);

    // Both.
    /// Something in it could not be read. Then the members of a class are not known, and of a
    /// member that is what its code says.
    pub(crate) const BROKEN: Self = Self(1 << 22);
    /// Only for the code of its package, as things in Java are when nothing else is said.
    pub(crate) const PACKAGE: Self = Self(1 << 23);
    pub(crate) const PROTECTED: Self = Self(1 << 24);
    /// `open` or `sealed` in Kotlin.
    pub(crate) const OPEN: Self = Self(1 << 27);

    pub(crate) fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub(crate) fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

stored! {
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum ClassKind {
        #[default]
        Class,
        Interface,
        Enum,
        Record,
        Annotation,
        /// A Kotlin `object`, also a companion.
        Object,
        /// `new T() { .. }`, `object : T { .. }`, or the body of an enum constant.
        Anonymous,
        /// What Java sees of the functions and properties at the top of a Kotlin file.
        File,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum Owner {
        #[default]
        File,
        Class(ClassIndex),
        /// Inside of the body of a member.
        Member(MemberIndex),
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Class {
        pub name: Word,
        pub kind: ClassKind,
        pub flags: Flags,
        pub owner: Owner,
        /// The local class before this one in the blocks around it, whose name is known here too.
        pub previous: Option<ClassIndex>,
        pub parameters: Box<[TypeParameter]>,
        pub supers: Box<[Super]>,
        pub members: Vec<MemberIndex>,
        pub classes: Vec<ClassIndex>,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct TypeParameter {
        pub name: Word,
        pub bounds: Box<[TypeId]>,
        /// `out T` in Kotlin.
        pub is_out: bool,
        /// `in T` in Kotlin.
        pub is_in: bool,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct Super {
        pub ty: TypeId,
        /// Kotlin writes the constructor call of a class behind its name.
        pub is_called: bool,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum MemberKind {
        #[default]
        Method,
        Constructor,
        Field,
        Property,
        EnumConstant,
        /// Code that runs with the constructors.
        Initializer,
        Alias,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Member {
        pub kind: MemberKind,
        pub name: Word,
        pub flags: Flags,
        /// The class, or the member whose code a local function is in.
        pub owner: Owner,
        pub values: Box<[Parameter]>,
        /// The type of a value or result, or what an alias stands for. Without one it is `void`,
        /// inferred or unknown.
        pub ty: Option<TypeId>,
        pub body: Option<Body>,
        pub more: Option<Box<More>>,
    }

    /// What few members have. Projects have so many of them that the room for it matters.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct More {
        /// The last local class before a local function.
        pub previous: Option<ClassIndex>,
        pub parameters: Box<[TypeParameter]>,
        pub receiver: Option<TypeId>,
        pub getter: Option<Body>,
        pub setter: Option<Box<Setter>>,
        /// How the other language calls a method, or the getter and the setter of a property.
        pub other_names: Vec<Name>,
        /// The body of an enum constant.
        pub constant_class: Option<ClassIndex>,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Setter {
        pub value: Ident,
        pub body: Body,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Parameter {
        pub name: Word,
        pub ty: Option<TypeId>,
        pub is_vararg: bool,
        pub has_default: bool,
        /// `context(name: Type)` in Kotlin, which callers do not pass.
        pub is_context: bool,
        /// The property or field that this parameter declares too.
        pub property: Option<MemberIndex>,
        pub default: Option<Body>,
    }

    /// Where it is in the text is in [`Ast::imports`].
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Import {
        pub path: Box<[Name]>,
        pub alias: Option<Name>,
        pub is_star: bool,
        pub is_static: bool,
        /// How many of the names are those of packages, if classes start with a large letter.
        pub packages: u8,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Primitive {
        Boolean,
        Byte,
        Short,
        Char,
        Int,
        Long,
        Float,
        Double,
    }
}

impl Primitive {
    pub(crate) const ALL: [(Self, &str, &str, &str); 8] = [
        (Self::Boolean, "boolean", "Boolean", "Boolean"),
        (Self::Byte, "byte", "Byte", "Byte"),
        (Self::Short, "short", "Short", "Short"),
        (Self::Char, "char", "Character", "Char"),
        (Self::Int, "int", "Integer", "Int"),
        (Self::Long, "long", "Long", "Long"),
        (Self::Float, "float", "Float", "Float"),
        (Self::Double, "double", "Double", "Double"),
    ];

    /// The primitive type with this name in Java.
    pub(crate) fn from_java(name: &str) -> Option<Self> {
        let found = Self::ALL.iter().find(|(_, java, ..)| *java == name);
        found.map(|(primitive, ..)| *primitive)
    }
}

/// `a.b.Outer<A>.Inner<B>`. Most types have only one part, which needs no list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypePath {
    One(TypePart),
    More(Box<[TypePart]>),
}

impl From<Vec<TypePart>> for TypePath {
    fn from(mut parts: Vec<TypePart>) -> Self {
        match (parts.pop(), parts.is_empty()) {
            (Some(only), true) => Self::One(only),
            (last, _) => {
                parts.extend(last);
                Self::More(parts.into())
            }
        }
    }
}

impl std::ops::Deref for TypePath {
    type Target = [TypePart];

    fn deref(&self) -> &[TypePart] {
        match self {
            Self::One(only) => std::slice::from_ref(only),
            Self::More(parts) => parts,
        }
    }
}

impl Written for TypePath {
    fn write(&self, out: &mut Out) {
        (**self).write(out);
    }
}

impl Stored for TypePath {
    fn read(from: &mut In<'_>) -> Option<Self> {
        Vec::read(from).map(Self::from)
    }
}

stored! {
    /// A type as the file writes it.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub enum TypeRef {
        #[default]
        Unknown,
        Void,
        Primitive(Primitive),
        Named(TypePath),
        Array(TypeId),
        /// `?`, or `*` in Kotlin.
        Any,
        /// `? extends T`, or `out T`.
        Out(TypeId),
        /// `? super T`, or `in T`.
        In(TypeId),
        /// `R.(A) -> B`. The receiver counts as the first of the parameters.
        Function {
            has_receiver: bool,
            /// `context(C)` in front of it. They are not among the parameters.
            contexts: Box<[TypeId]>,
            parameters: Box<[TypeId]>,
            result: TypeId,
        },
        /// `A & B`.
        All(Box<[TypeId]>),
        /// `T?` in Kotlin.
        Nullable(TypeId),
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct TypePart {
        pub name: Ident,
        pub arguments: Box<[TypeId]>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Literal {
        Null,
        Text,
        Boolean(bool),
        Primitive(Primitive),
        /// A Kotlin number that ends with `u`.
        Unsigned,
        /// One that ends with `uL`, or does not fit into an `UInt`.
        UnsignedLong,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Operator {
        Add,
        Subtract,
        Multiply,
        Divide,
        Remainder,
        /// Bits and shifts, which only Java has as operators.
        Bits,
        Shift,
        And,
        Or,
        Equal,
        /// `!=` and `!==` in Kotlin.
        Unequal,
        /// `===` in Kotlin.
        Identical,
        Less,
        Range,
        RangeUntil,
        /// `in`. The object with the values is on the right.
        In,
        Elvis,
        Not,
        Plus,
        Minus,
        Increment,
        Decrement,
        /// `!!`.
        NotNull,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub enum Expr {
        #[default]
        Missing,
        /// Code that has no meaning of its own here. Its parts still have one.
        Unknown(Box<[ExprId]>),
        Literal(Literal),
        /// Text with code in it.
        Template(Box<[ExprId]>),
        Name(Ident),
        /// `this`, `this@label` or `Outer.this`.
        This(Option<Ident>),
        /// `super`, `super<Type>`, `super@label` or `Outer.super`.
        Super {
            ty: Option<TypeId>,
            label: Option<Ident>,
        },
        Field {
            on: ExprId,
            name: Ident,
            /// Whether it is behind `?.`.
            is_safe: bool,
        },
        Call(Box<Call>),
        /// Calls a value: `(f)(x)`.
        Invoke(Box<Invoke>),
        /// `new T(..) { .. }`.
        New(Box<New>),
        /// `this(..)` and `super(..)` in constructors, or the arguments of an enum constant.
        Construct(Box<Construct>),
        /// `new T[..]`. The type is that of the array.
        NewArray {
            ty: TypeId,
            parts: Box<[ExprId]>,
        },
        /// `{ a, b }` for arrays in Java, `[a, b]` in Kotlin.
        List(Box<[ExprId]>),
        Object(ClassIndex),
        Lambda(Box<Lambda>),
        /// `on::name`. Without a name it is a constructor.
        Reference {
            on: Option<ExprId>,
            name: Option<Ident>,
            /// `Type?::name`.
            is_for_null: bool,
        },
        /// `T.class` or `T::class`.
        ClassOf(ExprId),
        /// A type where an expression is expected.
        Type(TypeId),
        Index {
            on: ExprId,
            arguments: Box<[ExprId]>,
            /// The opening bracket.
            span: Span,
        },
        Unary {
            operator: Operator,
            on: ExprId,
            span: Span,
        },
        Binary {
            operator: Operator,
            left: ExprId,
            right: ExprId,
            span: Span,
        },
        /// `left name right` in Kotlin.
        Infix {
            left: ExprId,
            name: Ident,
            right: ExprId,
        },
        Assign {
            operator: Option<Operator>,
            left: ExprId,
            right: ExprId,
            span: Span,
        },
        Cast {
            on: ExprId,
            ty: TypeId,
            /// `as?`.
            is_safe: bool,
        },
        Is {
            on: ExprId,
            pattern: Pattern,
            is_negated: bool,
        },
        If(Box<If>),
        /// `when` and `switch`.
        When(Box<When>),
        Try(Box<Try>),
        Block(Box<[ExprId]>),
        /// Several expressions in one scope that is not their own, such as `int a, b`.
        Sequence(Box<[ExprId]>),
        Variable(Box<Variable>),
        Class(ClassIndex),
        Function(MemberIndex),
        For(Box<For>),
        ForEach(Box<ForEach>),
        While {
            condition: ExprId,
            body: ExprId,
            /// `do .. while`.
            is_after: bool,
            exit: Exit,
        },
        /// A `switch` or a statement with a label that a `break` leaves. The code behind it is
        /// reached although a part of it jumps.
        Reached(ExprId),
        /// Says that the code from an expression up to here assigns to something, and can run again.
        Repeats(ExprId),
        Return {
            value: Option<ExprId>,
            label: Option<Ident>,
        },
        Throw(ExprId),
        /// The value of a Java `switch`.
        Yield(ExprId),
        /// `break` and `continue`.
        Jump,
        Labeled {
            label: Ident,
            body: ExprId,
        },
    }
}

stored! {
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct Argument {
        pub name: Option<Ident>,
        pub value: ExprId,
        /// `*values`.
        pub is_spread: bool,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Call {
        pub on: Option<ExprId>,
        /// Whether it is behind `?.`, and may not run.
        pub is_safe: bool,
        pub name: Ident,
        pub types: Box<[TypeId]>,
        pub arguments: Box<[Argument]>,
        /// Whether the last argument is a lambda behind the parentheses.
        pub has_trailing: bool,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Invoke {
        pub on: ExprId,
        pub arguments: Box<[Argument]>,
        pub has_trailing: bool,
        pub span: Span,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct New {
        /// The object around that of an inner class: `outer.new Inner()`.
        pub outer: Option<ExprId>,
        pub ty: TypeId,
        pub arguments: Box<[Argument]>,
        pub class: Option<ClassIndex>,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub enum Constructed {
        #[default]
        This,
        Super,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Construct {
        pub what: Constructed,
        pub outer: Option<ExprId>,
        pub arguments: Box<[Argument]>,
        /// The keyword, the name of the super class, or that of the enum constant.
        pub span: Span,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Lambda {
        pub parameters: Box<[Pattern]>,
        /// Kotlin has `it` in lambdas without a list of parameters.
        pub has_parameters: bool,
        pub body: ExprId,
        /// `fun T.(x: A): B { .. }` can say more than a lambda.
        pub function: Option<Box<AnonymousFunction>>,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct AnonymousFunction {
        pub receiver: Option<TypeId>,
        pub result: Option<TypeId>,
        /// Whether the body is a value instead of a block.
        pub is_value: bool,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub enum Pattern {
        /// `_`, or something unknown.
        #[default]
        Any,
        Name {
            name: Ident,
            ty: Option<TypeId>,
        },
        Type(TypeId),
        /// `T(var a, B b)`.
        Record {
            ty: TypeId,
            parts: Box<[Pattern]>,
        },
        /// `(a, b)`.
        Parts(Box<[Pattern]>),
        /// `(val a = b)`, which takes the property `b`. In `(val a)` it has the same name.
        Property {
            name: Ident,
            ty: Option<TypeId>,
            property: Ident,
        },
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct If {
        /// Conditions with what follows from them. `else if` adds one.
        pub branches: Box<[(ExprId, ExprId)]>,
        pub otherwise: Option<ExprId>,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct When {
        pub subject: Option<ExprId>,
        /// `when (val name = subject)`.
        pub variable: Option<Pattern>,
        pub entries: Box<[Entry]>,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Entry {
        pub conditions: Box<[Condition]>,
        pub guard: Option<ExprId>,
        pub body: ExprId,
        /// `case x:` goes on with the next entry, `case x ->` does not.
        pub falls_through: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Condition {
        Value(ExprId),
        Matches { pattern: Pattern, is_negated: bool },
        In { values: ExprId, span: Span },
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Try {
        pub resources: Box<[ExprId]>,
        pub body: ExprId,
        pub catches: Box<[Catch]>,
        pub finally: Option<ExprId>,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Catch {
        pub name: Ident,
        pub types: Box<[TypeId]>,
        pub body: ExprId,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Variable {
        pub pattern: Pattern,
        pub value: Option<ExprId>,
        pub is_delegated: bool,
        /// `val` in Kotlin.
        pub is_fixed: bool,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct For {
        pub start: Box<[ExprId]>,
        pub condition: Option<ExprId>,
        pub update: Box<[ExprId]>,
        pub body: ExprId,
        pub exit: Exit,
    }

    /// What is known behind a loop.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub enum Exit {
        /// Nothing, because a `break` can leave it.
        #[default]
        Break,
        /// The condition is false.
        Condition,
        /// The loop never ends.
        Never,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct ForEach {
        pub pattern: Pattern,
        pub values: ExprId,
        pub body: ExprId,
    }
}

stored! {
    /// Expressions with the types in them.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Code {
        pub exprs: Vec<Expr>,
        pub types: Vec<TypeRef>,
    }

    /// What other files can depend on.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Facts {
        pub language: Language,
        pub package: Vec<Word>,
        pub imports: Vec<Import>,
        pub classes: Vec<Class>,
        pub members: Vec<Member>,
        /// The types of all declarations, and the code that gives a declaration its type.
        pub code: Code,
        /// Set if the declarations are not known. Then the lists are empty.
        pub gap: Option<Gap>,
        /// All words of the file, if one of its classes has members that could not be read.
        pub words: Vec<Name>,
        pub made: Vec<Made>,
    }

    /// What a member can be called that an annotation makes.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Made {
        /// `None` for a member of a class that the annotation makes, too.
        pub class: Option<ClassIndex>,
        pub name: Name,
    }

    /// What there is to know about a file that cannot be read. It could declare anything, but only
    /// with names that are in it.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Gap {
        /// Whether the package is known.
        pub has_package: bool,
        pub names: Vec<Name>,
    }
}

/// Where the names of an import are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportSpans {
    pub path: Box<[Span]>,
    pub alias: Option<Span>,
}

/// Where an annotation is, which decides what its names mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub owner: Owner,
    pub ty: TypeId,
    pub arguments: Box<[Argument]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ast {
    pub facts: Facts,
    /// The places of the imports among the facts.
    pub imports: Vec<ImportSpans>,
    /// All other code, which matters only to the file itself.
    pub bodies: Code,
    /// Their types and arguments are in `bodies`.
    pub annotations: Vec<Annotation>,
    /// Whether it is not clear what the file declares, because something is nested too deep or not
    /// where it belongs.
    pub is_cut: bool,
    /// The code of members with something in it that could not be read. Sorted, and none is inside
    /// of another one.
    pub broken: Vec<Span>,
}

impl Member {
    pub(crate) fn more(&self) -> &More {
        static NOTHING: LazyLock<More> = LazyLock::new(More::default);
        self.more.as_deref().unwrap_or(&NOTHING)
    }

    /// Changes what few members have. Nothing takes no room.
    pub(crate) fn with_more(&mut self, change: impl FnOnce(&mut More)) {
        let mut more = self.more.take().unwrap_or_default();
        change(&mut more);
        self.more = Some(more).filter(|more| **more != More::default());
    }
}

impl Ast {
    pub(crate) fn code(&self, body: Body) -> &Code {
        if body.is_fact {
            &self.facts.code
        } else {
            &self.bodies
        }
    }
}

/// The most parameters, bounds and supertypes that a declaration can have. The
/// virtual machine takes no more parameters, and real code is far away from the others.
pub(crate) const MAX_PARAMETERS: usize = 255;

/// The most type parameters. The types that replace them are looked for one by one.
pub(crate) const MAX_TYPE_PARAMETERS: usize = 64;

/// The most names in a path. Every package is a part of the next one.
pub(crate) const MAX_PATH: usize = 64;

impl Facts {
    /// Whether these can be the facts of a file: numbers of declarations lead to one, nothing is
    /// inside of itself or at two places, and no list is too long.
    pub(crate) fn is_sound(&self) -> bool {
        let is_known = |owner: Owner| match owner {
            Owner::File => true,
            Owner::Class(class) => class.at() < self.classes.len(),
            Owner::Member(member) => member.at() < self.members.len(),
        };
        let has_class = |index: ClassIndex| is_known(Owner::Class(index));
        let has_member = |index: MemberIndex| is_known(Owner::Member(index));
        let classes = self.classes.iter().map(|class| class.owner);
        let members = self.members.iter().map(|member| member.owner);
        if !classes.chain(members).all(is_known) || !self.is_nested_well() {
            return false;
        }
        let are_short = |parameters: &[TypeParameter]| {
            let mut bounds = parameters.iter().map(|own| own.bounds.len());
            parameters.len() <= MAX_TYPE_PARAMETERS && bounds.all(|count| count <= MAX_PARAMETERS)
        };
        let classes = self.classes.iter().enumerate().all(|(index, class)| {
            // The lists are in the order of the code, so nothing is in them twice.
            let owner = Owner::Class(ClassIndex(index as u32));
            let own_members = class.members.iter().map(|member| member.0);
            let own_classes = class.classes.iter().map(|class| class.0);
            own_members.is_sorted_by(|one, other| one < other)
                && own_classes.is_sorted_by(|one, other| one < other)
                && class
                    .members
                    .iter()
                    .all(|own| has_member(*own) && self.members[own.at()].owner == owner)
                && class
                    .classes
                    .iter()
                    .all(|own| has_class(*own) && self.classes[own.at()].owner == owner)
                && class.previous.is_none_or(|previous| previous.at() < index)
                && class.supers.len() <= MAX_PARAMETERS
                && are_short(&class.parameters)
        });
        let members = self.members.iter().all(|member| {
            let mut values = member.values.iter();
            let more = member.more();
            more.previous.is_none_or(has_class)
                && more.constant_class.is_none_or(has_class)
                && values.all(|value| value.property.is_none_or(has_member))
                && member.values.len() <= MAX_PARAMETERS
                && are_short(&more.parameters)
        });
        let mut paths = self.imports.iter().map(|import| import.path.len());
        let mut types = self.code.types.iter();
        classes
            && members
            && self
                .made
                .iter()
                .all(|made| made.class.is_none_or(has_class))
            && self.package.len() <= MAX_PATH
            && paths.all(|count| count <= MAX_PATH)
            && types.all(|ty| match ty {
                TypeRef::Named(parts) => parts.len() <= MAX_PATH,
                _ => true,
            })
            && self.code.exprs.iter().all(|expr| match expr {
                Expr::Object(class) | Expr::Class(class) => has_class(*class),
                Expr::Function(member) => has_member(*member),
                Expr::New(new) => new.class.is_none_or(has_class),
                _ => true,
            })
    }

    /// Whether the declarations around everything end at the file. Each is looked at once.
    fn is_nested_well(&self) -> bool {
        let count = self.classes.len();
        let number = |owner: Owner| match owner {
            Owner::File => None,
            Owner::Class(class) => Some(class.at()),
            Owner::Member(member) => Some(count + member.at()),
        };
        let around = |at: usize| match at.checked_sub(count) {
            None => number(self.classes[at].owner),
            Some(member) => number(self.members[member].owner),
        };
        // How deep something is, as soon as that is known.
        let mut depths = vec![0u32; count + self.members.len()];
        for start in 0..depths.len() {
            let mut way = Vec::new();
            let mut at = Some(start);
            let mut depth = loop {
                match at {
                    None => break 0,
                    Some(at) if depths[at] > 0 => break depths[at],
                    Some(here) => {
                        // Readers go no deeper than a budget does, with two levels for each.
                        if way.len() > MAX_LEVELS {
                            return false;
                        }
                        way.push(here);
                        at = around(here);
                    }
                }
            };
            for at in way.into_iter().rev() {
                depth += 1;
                depths[at] = depth;
            }
            if depth as usize > MAX_LEVELS {
                return false;
            }
        }
        true
    }
}

const MAX_LEVELS: usize = 1_000;
