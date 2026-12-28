//! Reading and writing SCIP indexes, limited to the parts of the format Frigg uses.
//!
//! A SCIP index is one protobuf message that is mostly a long list of documents. [`reader`] borrows
//! from the payload and decodes one document at a time, so an index never exists as an object tree.
//! [`writer`] emits one document at a time for indexers that live inside Frigg. Both follow the
//! public protobuf wire format and the field numbers of the public SCIP schema.

pub(super) mod reader;
pub(super) mod wire;
mod writer;

pub(crate) use writer::put_document;
pub use writer::{
    ScipDocument, ScipMetadata, ScipOccurrence, ScipRange, ScipRelationship, ScipSymbol, ScipWriter,
};

/// Declares the symbol kinds of the SCIP schema once, for reading, writing, and display.
macro_rules! scip_symbol_kinds {
    ($($variant:ident = $number:literal => $name:literal,)+) => {
        /// Symbol kind from the SCIP schema (`SymbolInformation.Kind`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(i32)]
        pub enum ScipSymbolKind {
            $($variant = $number,)+
        }

        impl ScipSymbolKind {
            /// The kind for a number in a SCIP file, or `None` for numbers the schema leaves unused.
            pub const fn from_number(number: i32) -> Option<Self> {
                match number {
                    $($number => Some(Self::$variant),)+
                    _ => None,
                }
            }

            /// Snake-case label that Frigg stores and returns for this kind.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }
        }
    };
}

scip_symbol_kinds! {
    Unspecified = 0 => "unspecified_kind",
    Array = 1 => "array",
    Assertion = 2 => "assertion",
    AssociatedType = 3 => "associated_type",
    Attribute = 4 => "attribute",
    Axiom = 5 => "axiom",
    Boolean = 6 => "boolean",
    Class = 7 => "class",
    Constant = 8 => "constant",
    Constructor = 9 => "constructor",
    DataFamily = 10 => "data_family",
    Enum = 11 => "enum",
    EnumMember = 12 => "enum_member",
    Event = 13 => "event",
    Fact = 14 => "fact",
    Field = 15 => "field",
    File = 16 => "file",
    Function = 17 => "function",
    Getter = 18 => "getter",
    Grammar = 19 => "grammar",
    Instance = 20 => "instance",
    Interface = 21 => "interface",
    Key = 22 => "key",
    Lang = 23 => "lang",
    Lemma = 24 => "lemma",
    Macro = 25 => "macro",
    Method = 26 => "method",
    MethodReceiver = 27 => "method_receiver",
    Message = 28 => "message",
    Module = 29 => "module",
    Namespace = 30 => "namespace",
    Null = 31 => "null",
    Number = 32 => "number",
    Object = 33 => "object",
    Operator = 34 => "operator",
    Package = 35 => "package",
    PackageObject = 36 => "package_object",
    Parameter = 37 => "parameter",
    ParameterLabel = 38 => "parameter_label",
    Pattern = 39 => "pattern",
    Predicate = 40 => "predicate",
    Property = 41 => "property",
    Protocol = 42 => "protocol",
    Quasiquoter = 43 => "quasiquoter",
    SelfParameter = 44 => "self_parameter",
    Setter = 45 => "setter",
    Signature = 46 => "signature",
    Subscript = 47 => "subscript",
    String = 48 => "string",
    Struct = 49 => "struct",
    Tactic = 50 => "tactic",
    Theorem = 51 => "theorem",
    ThisParameter = 52 => "this_parameter",
    Trait = 53 => "trait",
    Type = 54 => "type",
    TypeAlias = 55 => "type_alias",
    TypeClass = 56 => "type_class",
    TypeFamily = 57 => "type_family",
    TypeParameter = 58 => "type_parameter",
    Union = 59 => "union",
    Value = 60 => "value",
    Variable = 61 => "variable",
    Contract = 62 => "contract",
    Error = 63 => "error",
    Library = 64 => "library",
    Modifier = 65 => "modifier",
    AbstractMethod = 66 => "abstract_method",
    MethodSpecification = 67 => "method_specification",
    ProtocolMethod = 68 => "protocol_method",
    PureVirtualMethod = 69 => "pure_virtual_method",
    TraitMethod = 70 => "trait_method",
    TypeClassMethod = 71 => "type_class_method",
    Accessor = 72 => "accessor",
    Delegate = 73 => "delegate",
    MethodAlias = 74 => "method_alias",
    SingletonClass = 75 => "singleton_class",
    SingletonMethod = 76 => "singleton_method",
    StaticDataMember = 77 => "static_data_member",
    StaticEvent = 78 => "static_event",
    StaticField = 79 => "static_field",
    StaticMethod = 80 => "static_method",
    StaticProperty = 81 => "static_property",
    StaticVariable = 82 => "static_variable",
    Extension = 84 => "extension",
    Mixin = 85 => "mixin",
    Concept = 86 => "concept",
}

/// Field numbers from the SCIP schema for the messages Frigg reads or writes.
mod field {
    pub(super) mod index {
        pub const METADATA: u32 = 1;
        pub const DOCUMENTS: u32 = 2;
    }
    pub(super) mod metadata {
        pub const TOOL_INFO: u32 = 2;
        pub const PROJECT_ROOT: u32 = 3;
        pub const TEXT_DOCUMENT_ENCODING: u32 = 4;
    }
    pub(super) mod tool_info {
        pub const NAME: u32 = 1;
        pub const VERSION: u32 = 2;
    }
    pub(super) mod document {
        pub const RELATIVE_PATH: u32 = 1;
        pub const OCCURRENCES: u32 = 2;
        pub const SYMBOLS: u32 = 3;
        pub const LANGUAGE: u32 = 4;
        pub const POSITION_ENCODING: u32 = 6;
    }
    pub(super) mod occurrence {
        pub const RANGE: u32 = 1;
        pub const SYMBOL: u32 = 2;
        pub const SYMBOL_ROLES: u32 = 3;
        pub const SINGLE_LINE_RANGE: u32 = 8;
        pub const MULTI_LINE_RANGE: u32 = 9;
    }
    pub(super) mod symbol_information {
        pub const SYMBOL: u32 = 1;
        pub const RELATIONSHIPS: u32 = 4;
        pub const KIND: u32 = 5;
        pub const DISPLAY_NAME: u32 = 6;
    }
    pub(super) mod relationship {
        pub const SYMBOL: u32 = 1;
        pub const IS_REFERENCE: u32 = 2;
        pub const IS_IMPLEMENTATION: u32 = 3;
        pub const IS_TYPE_DEFINITION: u32 = 4;
        pub const IS_DEFINITION: u32 = 5;
    }
}

#[cfg(test)]
mod tests;
