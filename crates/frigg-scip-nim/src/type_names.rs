//! Resolves references in Nim type annotations, declarations and concept requirements.
//! Embedded values such as field defaults and variant labels use expression lookup.

use frigg_scip::SymbolKind;
use frigg_syntax::Node;

use crate::code::UNKNOWN;
use crate::engine::{Again, Binding, Engine, Mention, only_type};
use crate::facts::name_of;
use crate::lower::{Lower, list};
use crate::project::address;
use crate::syntax::{Kind, NodeExt};
use crate::types::{Decl, Id, Meaning, Ty};

impl Engine<'_, '_> {
    /// Tuple fields outside module declarations need fresh local symbols.
    pub(crate) fn type_of(&mut self, node: Node<'_>) -> Ty {
        let code = Lower::new(self.text, self.budget()).type_code(node);
        let mut fields = Vec::new();
        code.tuple_fields(&mut |_, name| fields.push(name));
        for name in &fields {
            let id = self.new_local();
            self.ids.insert(address(name), id);
            self.define_at((name.at.start, name.at.end), id, SymbolKind::Field, UNKNOWN);
        }
        let ty = self.ty(&code);
        for name in &fields {
            self.ids.remove(&address(name));
        }
        self.type_names(node);
        ty
    }

    /// Module declarations already have symbols from project indexing.
    pub(crate) fn item_type(&mut self, node: Node<'_>) -> Ty {
        let code = Lower::new(self.text, self.budget()).type_code(node);
        let ty = self.ty(&code);
        self.type_names(node);
        ty
    }

    pub(crate) fn type_names(&mut self, node: Node<'_>) {
        let budget = self.budget();
        let done = budget.deeper(|| self.read_type_names(node));
        self.is_cut |= done.is_none();
    }

    fn read_type_names(&mut self, node: Node<'_>) {
        match node.k() {
            Kind::Identifier | Kind::Quoted => self.type_name(node),
            Kind::Dot => {
                let (left, right) = (node.field("left"), node.field("right"));
                let (Some(left), Some(right)) = (left, right) else {
                    return;
                };
                let module = match left.is_name() {
                    true => self.module(self.name_in(left)),
                    false => None,
                };
                match module {
                    Some(Some(module)) => {
                        self.mention(
                            left,
                            match module.is_library {
                                true => Mention::Outside,
                                false => Mention::Refer(Id::Key(module.key)),
                            },
                        );
                        let found = self.exported(&module, self.name_in(right));
                        match only_type(&found) {
                            Some(decl) => self.refer(right, &decl.clone()),
                            None => self.mention_any(right, &found),
                        }
                    }
                    Some(None) => {
                        self.mention_external_module(left);
                        self.mention(right, Mention::Outside);
                    }
                    None => _ = self.value(node, UNKNOWN),
                }
            }
            Kind::Infix => {
                let sign = node
                    .field("operator")
                    .map_or("", |sign| sign.text(self.text));
                let is_type = matches!(sign, "|" | "or" | "and" | "not" | "->");
                for part in [node.field("left"), node.field("right")]
                    .into_iter()
                    .flatten()
                {
                    match is_type {
                        true => self.type_names(part),
                        false => _ = self.value(part, UNKNOWN),
                    }
                }
                if is_type && let Some(sign) = node.field("operator") {
                    self.mention(sign, Mention::Outside);
                }
            }
            Kind::Prefix => {
                let is_not = node
                    .field("operator")
                    .is_some_and(|sign| sign.text(self.text) == "not");
                for part in node.parts().filter(|part| part.k() != Kind::Operator) {
                    match is_not {
                        true => self.type_names(part),
                        false => _ = self.value(part, UNKNOWN),
                    }
                }
            }
            Kind::Colon => node
                .field("right")
                .into_iter()
                .for_each(|ty| self.type_names(ty)),
            Kind::ProcType
            | Kind::IteratorType
            | Kind::ProcValue
            | Kind::FuncValue
            | Kind::IteratorValue => {
                let list = node
                    .field("parameters")
                    .into_iter()
                    .flat_map(NodeExt::parts);
                self.open_scope();
                for part in list.filter(|part| part.k() == Kind::Parameter) {
                    part.field("type")
                        .into_iter()
                        .for_each(|ty| self.type_names(ty));
                    part.field("value")
                        .into_iter()
                        .for_each(|value| _ = self.value(value, UNKNOWN));
                    let names = part
                        .part(Kind::Symbols)
                        .into_iter()
                        .flat_map(NodeExt::parts);
                    for name in names.filter_map(|symbol| symbol.field("name")) {
                        self.declare_local(name, SymbolKind::Parameter, Ty::Unknown, false);
                    }
                }
                node.field("return_type")
                    .into_iter()
                    .for_each(|ty| self.type_names(ty));
                self.close_scope();
                node.part(Kind::Pragmas)
                    .into_iter()
                    .for_each(|list| self.pragmas(list));
            }
            Kind::Object | Kind::ObjectType => {
                node.field("inherits")
                    .into_iter()
                    .for_each(|parent| self.type_names(parent));
                self.field_types(node, UNKNOWN);
            }
            Kind::TupleType => self.field_types(node, UNKNOWN),
            Kind::Enum => {
                for field in node.parts().filter(|part| part.k() == Kind::EnumField) {
                    for part in field.parts() {
                        match part.k() {
                            Kind::Symbol => {
                                part.part(Kind::Pragmas)
                                    .into_iter()
                                    .for_each(|list| self.pragmas(list));
                            }
                            _ => _ = self.value(part, UNKNOWN),
                        }
                    }
                }
            }
            Kind::Concept => self.concept(node),
            Kind::EnumType => {}
            Kind::Curly => node
                .field("left")
                .into_iter()
                .for_each(|ty| self.type_names(ty)),
            Kind::TypeExpression
            | Kind::Parenthesized
            | Kind::RefType
            | Kind::PointerType
            | Kind::VarType
            | Kind::Distinct
            | Kind::Bracket
            | Kind::Call
            | Kind::Arguments
            | Kind::Tuple => node.parts().for_each(|part| self.type_names(part)),
            Kind::Pragmas => self.pragmas(node),
            _ => _ = self.value(node, UNKNOWN),
        }
    }

    pub(crate) fn concept(&mut self, node: Node<'_>) {
        self.open_scope();
        let subject = Ty::Typedesc(Ty::Unknown.into());
        if let Some(parameters) = node.field("parameters") {
            for parameter in parameters.parts() {
                // Modifiers such as `var` and `type` wrap the name in a parameter node.
                let name = match parameter.k() {
                    Kind::Error => continue,
                    Kind::Identifier | Kind::Quoted => Some(parameter),
                    _ => parameter.parts().next(),
                };
                let (kind, ty) = match parameter.k() {
                    Kind::TypeParameter => (SymbolKind::TypeParameter, subject.clone()),
                    _ => (SymbolKind::Parameter, Ty::Unknown),
                };
                if let Some(name) = name {
                    self.declare_local(name, kind, ty, false);
                }
            }
        } else {
            // Parameterless concepts have an implicit subject type.
            self.bind(
                name_of("Self"),
                Binding::Implicit(subject, Mention::Outside),
            );
        }
        if let Some(bases) = node.field("refines") {
            bases.parts().for_each(|base| self.type_names(base));
        }
        if let Some(body) = node.field("body") {
            let was = (self.again, self.in_concept);
            (self.again, self.in_concept) = (Again::Dotted, true);
            self.value(body, UNKNOWN);
            (self.again, self.in_concept) = was;
        }
        self.close_scope();
    }

    fn type_name(&mut self, node: Node<'_>) {
        if self.placeholder(node) {
            return;
        }
        let name = self.name_in(node);
        let mut found = self.candidates(name, false);
        // In `foo: string, bar: foo` only the second `foo` names a type.
        let is_value = |decl: &Decl| match &decl.meaning {
            Meaning::Value { ty, .. } => !matches!(ty.plain(), Ty::Typedesc(_)),
            _ => false,
        };
        if found.all.first().is_some_and(|(_, decl)| is_value(decl)) {
            let all = self.candidates(name, true);
            if only_type(&all).is_some() {
                found = all;
            }
        }
        match only_type(&found) {
            Some(decl) => self.refer(node, &decl.clone()),
            None => self.mention_any(node, &found),
        }
    }

    /// A variant object's discriminant supplies the expected type for `of` labels.
    fn field_types(&mut self, node: Node<'_>, selector: &Ty) {
        let mut selector = selector.clone();
        for part in node.parts() {
            match part.k() {
                Kind::Field | Kind::Discriminator => {
                    let ty = part.field("type").map(|ty| self.item_type(ty));
                    let ty = ty.unwrap_or(Ty::Unknown);
                    part.field("value")
                        .into_iter()
                        .for_each(|value| _ = self.value(value, &ty));
                    let names = part
                        .part(Kind::Symbols)
                        .into_iter()
                        .flat_map(NodeExt::parts);
                    for symbol in names {
                        symbol
                            .part(Kind::Pragmas)
                            .into_iter()
                            .for_each(|list| self.pragmas(list));
                    }
                    if part.k() == Kind::Discriminator {
                        selector = ty;
                    }
                }
                Kind::Fields
                | Kind::Variant
                | Kind::Conditional
                | Kind::OfBranch
                | Kind::ElifBranch
                | Kind::ElseBranch => {
                    let inner = selector.clone();
                    let budget = self.budget();
                    let done = budget.deeper(|| self.field_types(part, &inner));
                    self.is_cut |= done.is_none();
                }
                _ if part.field_name() == Some("values") => {
                    list(part)
                        .into_iter()
                        .for_each(|value| _ = self.value(value, &selector));
                }
                _ if part.field_name() == Some("condition") => _ = self.value(part, UNKNOWN),
                _ => {}
            }
        }
    }
}
