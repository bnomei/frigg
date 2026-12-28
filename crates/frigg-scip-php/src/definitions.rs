//! What a file declares, and what that implements.

use std::ops::Range;

use frigg_scip::{Definition, SymbolKind, Writer};

use crate::Php;
use crate::facts::{ClassKind, Member, Space};
use crate::infer::Infer;
use crate::lower::Lowered;
use crate::project::{ClassEntry, Keys};
use crate::syntax::Span;
use crate::types::class_name;
use crate::view::{Instance, ProjectView};

fn range(place: Span) -> Range<usize> {
    place.start as usize..place.end as usize
}

/// The last part of a full name.
fn short(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

fn kind(member: &Member) -> SymbolKind {
    match member.space {
        Space::Method if member.text.eq_ignore_ascii_case("__construct") => SymbolKind::Constructor,
        Space::Method if member.is_static => SymbolKind::StaticMethod,
        Space::Method => SymbolKind::Method,
        Space::Property => SymbolKind::Property,
        Space::Constant if member.is_case => SymbolKind::EnumMember,
        Space::Constant => SymbolKind::Constant,
    }
}

/// What a relation to a class or a member costs. A line of classes has many for every byte, and each
/// repeats a symbol in the index.
const RELATION: usize = 64;

/// Writes all definitions of a file except for variables. `keys` belong to what is in `lowered`.
pub(crate) fn define(
    view: ProjectView<'_, '_>,
    keys: &Keys,
    lowered: &Lowered,
    out: &mut Writer<'_, Php>,
) {
    let code = &lowered.code;
    let infer = Infer::new(view);
    let classes = code
        .classes
        .iter()
        .zip(&lowered.class_places)
        .zip(&keys.classes);
    for ((class, places), (key, members)) in classes {
        let Some(entry) = view.class_at(*key) else {
            // The budget is spent, so nothing is known about parents.
            if let Some(name) = places.name {
                let name_only = Definition::new(short(&class.text), SymbolKind::Class);
                out.define(range(name), *key, name_only);
            }
            continue;
        };
        let instance = Instance::itself(entry);
        let ancestors = ancestors(view, entry);
        if let Some(name) = places.name {
            let implements = ancestors.iter().map(|ancestor| ancestor.class);
            let implements = implements.filter(|class| class.header.kind != ClassKind::Trait);
            let implements = implements.filter(|_| view.budget.spend(RELATION));
            let implements = implements.map(|class| class.key).collect::<Vec<_>>();
            let kind = match class.header.kind {
                ClassKind::Class => SymbolKind::Class,
                ClassKind::Interface => SymbolKind::Interface,
                ClassKind::Trait => SymbolKind::Trait,
                ClassKind::Enum => SymbolKind::Enum,
            };
            let definition = Definition {
                implements: &implements,
                ..Definition::new(short(&class.text), kind)
            };
            out.define(range(name), *key, definition);
        }
        for ((member, place), key) in class.members.iter().zip(&places.members).zip(members) {
            let name = member.space.name(&member.text);
            let mut implements = Vec::new();
            let is_replacing =
                !member.is_private() && !member.is_doc && name != class_name("__construct");
            if is_replacing {
                for ancestor in &ancestors {
                    let replaced = view.declared_by(ancestor, member.space, name);
                    let replaced = replaced.filter(|_| view.budget.spend(RELATION));
                    implements.extend(replaced.map(|found| found.member.key));
                }
            }
            let own = view.first_own(&instance, member.space, name);
            let own = own.filter(|found| found.member.key == *key);
            let ty = own.and_then(|found| infer.member_type(&found));
            let definition = Definition {
                implements: &implements,
                of_type: ty.and_then(|ty| view.class_of(&ty)),
                ..Definition::new(&member.text, kind(member))
            };
            out.define(range(*place), *key, definition);
        }
    }
    let functions = code
        .functions
        .iter()
        .zip(&lowered.function_places)
        .zip(&keys.functions);
    for ((function, place), key) in functions {
        let signature = &function.signature;
        let ty = infer.declared(signature.native.as_ref(), signature.doc.as_ref());
        let definition = Definition {
            of_type: ty.and_then(|ty| view.class_of(&ty)),
            ..Definition::new(short(&function.text), SymbolKind::Function)
        };
        out.define(range(*place), *key, definition);
    }
    let constants = code
        .constants
        .iter()
        .zip(&lowered.constant_places)
        .zip(&keys.constants);
    for ((constant, place), key) in constants {
        let definition = Definition {
            of_type: constant.ty.as_ref().and_then(|ty| view.class_of(ty)),
            ..Definition::new(short(&constant.text), SymbolKind::Constant)
        };
        out.define(range(*place), *key, definition);
    }
}

/// Everything of the project that a class is made from, directly or through others. Classes that a
/// file declares several times are not among them, because nobody knows which one it is.
fn ancestors<'v>(view: ProjectView<'v, '_>, class: &'v ClassEntry) -> Vec<Instance<'v>> {
    let mut found = Vec::new();
    view.ancestors(&Instance::itself(class), &mut |ancestor| {
        let is_certain = !ancestor.class.is_php && ancestor.class.others.is_empty();
        if ancestor.class.key != class.key && is_certain {
            found.push(ancestor.clone());
        }
        true
    });
    found
}
