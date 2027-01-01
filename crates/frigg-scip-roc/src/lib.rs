//! Resolves Roc imports, declarations and platform requirements across files.
//!
//! File-local type inference guides method, field and tag lookup. A method call can
//! resolve even with an unknown receiver if there is only one possible target.
//!
//! The resolver, symbol outlines and call classification share [`recover_legacy_tree`]
//! so they agree on source spans even when the grammar loses a declaration.

mod code;
mod facts;
mod library;
mod lower;
mod modules;
mod project;
mod read;
mod solve;
mod syntax;
mod types;

use std::borrow::Cow;
use std::ops::Range;

use frigg_scip::{
    Budget, Definition, Guess, Language, Name, Role, Source, SymbolKind, Symbols, Target, View,
    Writer,
};
use frigg_syntax::Node;
use rustc_hash::FxHashSet;

use facts::{Facts, Item};
pub use lower::{
    WildcardDeclaration, legacy_branch_callee, legacy_callback_callee, legacy_error_declarations,
    legacy_field_callees, legacy_grouped_callee, legacy_lambda, legacy_list_callees,
    legacy_local_calls, legacy_local_lambdas, legacy_nested_callee, legacy_parenthesized_callee,
    legacy_pipe_callees, legacy_predicate_callees, legacy_record_argument, legacy_record_callees,
    legacy_record_declarations, legacy_swallowed_lambda, legacy_tuple_arguments,
    legacy_wildcard_declaration, recover_legacy_backpasses, recover_legacy_tree, tag_name,
};
use project::{Answer, Project, Question, Sort};
use read::{At, Mention, Reader};
use syntax::{Kind, NodeExt};
use types::{Id, Ty};

enum HookResult {
    Builtin(&'static str),
    Ordering,
    Owner,
}

/// Keep the spelling of open references and the signature used for dispatch together.
fn binary_hook(written: &str) -> Option<(&'static str, HookResult)> {
    use HookResult::{Builtin, Owner};
    Some(match written {
        "==" | "!=" => ("is_eq", Builtin("Bool")),
        "<" => ("is_lt", Builtin("Bool")),
        "<=" => ("is_lte", Builtin("Bool")),
        ">" => ("is_gt", Builtin("Bool")),
        ">=" => ("is_gte", Builtin("Bool")),
        "+" => ("plus", Owner),
        "-" => ("minus", Owner),
        _ => return None,
    })
}

/// Indexes `.roc` sources with bundled built-in declarations via [`frigg_scip::update`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Roc;

impl Language for Roc {
    const NAME: &'static str = "roc";
    const VERSION: u64 = 89;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        path.ends_with(".roc").then_some(Role::Source)
    }

    fn library(&self) -> &[(&str, &str)] {
        library::FILES
    }

    fn open_name<'n>(&self, written: &'n str) -> Cow<'n, str> {
        // Implicit references use the syntax that triggers them as their spans.
        Cow::Borrowed(match written {
            "." => "map2",
            "\"" => "from_quote",
            "${" => "from_interpolation",
            "(" => "to_inspect",
            ")" => "to_hash",
            _ => binary_hook(written).map_or(written, |(name, _)| name),
        })
    }

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        // A broken pipe or record field can call or pass a shadowing local.
        !guess.before.ends_with(['@', '\\'])
            && !guess.before.split_once("->").is_some_and(|(head, _)| {
                head.rsplit_once('\\').is_some_and(|(_, args)| {
                    syntax::words(args).any(|(_, word)| word == guess.name)
                })
            })
            && !guess.before.trim_end().ends_with("|>")
            && !guess.before.rsplit_once("|>").is_some_and(|(_, stage)| {
                let stage = stage.trim_start();
                stage.starts_with(char::is_uppercase)
                    && stage.contains('.')
                    && stage.ends_with([' ', '\t'])
                    && !stage.contains(['(', '[', '{'])
            })
            && !guess.before.trim_end().ends_with(':')
            && !guess.written.ends_with('!')
            && !library::mentions(guess.name)
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        lower::declare(module_name(path), text, budget)
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        Project::new(sources, symbols, budget)
    }

    fn answer<'p>(
        &self,
        project: &'p Project,
        question: &Question,
        budget: &Budget,
    ) -> Option<Answer<'p>> {
        project.answer(question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        let Some(mut tree) = syntax::parse(text) else {
            return;
        };
        let collapsed = tree.root_node().is_error();
        let file = Name::of(path);
        let mut reader = Reader::new(view, file, text);
        let name = module_name(path);
        let facts = lower::declare_tree(name, text, &mut tree, view.budget());
        let root = tree.root_node();
        if let (Some((mut facts, legacy)), Some(Answer::File(answer))) =
            (facts, view.ask(Question::File(file)))
        {
            // Replay declaration order to recover the project's symbol keys.
            let mut keys = answer.keys.iter();
            facts::name_all(&mut facts, answer.module, &mut |_, _, name| {
                let (known, key) = keys.next()?;
                (*known == Name::of(name)).then_some(*key)
            });
            out.define(
                0..0,
                answer.module,
                Definition::new(name, SymbolKind::Module),
            );
            let is_module = facts.items.iter().any(|item| match item {
                Item::Type(ty) => &*ty.name.text == name,
                _ => false,
            });
            reader.module = is_module.then(|| Name::of(name));
            reader.retried_backpasses = collapsed && !root.is_error();
            reader.read(root, &facts, legacy);
        }
        write(root, reader, out);
    }
}

fn module_name(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".roc").unwrap_or(name)
}

fn range((start, end): At) -> Range<usize> {
    start as usize..end as usize
}

fn write(root: Node<'_>, mut reader: Reader<'_, '_, '_>, out: &mut Writer<'_, Roc>) {
    let target = |id: Id| match id {
        Id::Key(key) => Some(Target::Symbol(key)),
        Id::Local(number) => Some(Target::Local(number)),
        Id::Outside | Id::Site(_) => None,
    };
    let text = reader.text;
    let defined = std::mem::take(&mut reader.defined);
    for defined in &defined {
        let of_type = defined.ty.as_ref().map(|ty| reader.known(ty));
        let of_type = match of_type {
            Some(Ty::Named {
                id: Id::Key(key), ..
            }) if !reader.is_builtin(key) => Some(key),
            _ => None,
        };
        let definition = Definition {
            of_type,
            ..Definition::new(text.get(range(defined.at)).unwrap_or(""), defined.kind)
        };
        if let Some(target) = target(defined.id) {
            out.define(range(defined.at), target, definition);
        }
    }
    let (view, file) = (reader.view, reader.file);
    let known = |at: At, sort: Sort| {
        let name = Name::of(text.get(range(at)).unwrap_or(""));
        match view.ask(Question::Known { file, name, sort }) {
            Some(Answer::Known(known)) => Some(known),
            _ => None,
        }
    };
    reader.say_sites(|at| {
        let only = known(at, Sort::Method)?.only?;
        Some(Mention::Refer(Id::Key(only)))
    });
    let said = std::mem::take(&mut reader.said);
    let mut is_said: Vec<u32> = defined.iter().map(|defined| defined.at.0).collect();
    for (at, mention) in said {
        is_said.push(at.0);
        match mention {
            Mention::Refer(id) => match target(id) {
                Some(target) => out.refer(range(at), target),
                None => out.outside(range(at)),
            },
            Mention::Outside => out.outside(range(at)),
            Mention::Open => out.open(range(at)),
            Mention::OpenAs(name) => out.open_as(range(at), name),
        }
    }
    is_said.sort_unstable();
    // In a damaged legacy body the grammar sometimes drops a word entirely
    // or keeps an application head only as an annotation's type variable.
    // Unlike `names`, these candidates have no identifier node. A matching
    // declaration warrants an open site, never a link by spelling alone.
    if reader.is_legacy
        && (reader.retried_backpasses || root.is_error() && text.contains("<-"))
        && reader
            .budget
            .spend(defined.len() + root.descendants().len() + text.len())
    {
        let values: FxHashSet<_> = defined
            .iter()
            .filter(|d| {
                matches!(d.id, Id::Key(_))
                    && matches!(d.kind, SymbolKind::Function | SymbolKind::Constant)
                    && (d.at.0 == 0 || text.as_bytes()[d.at.0 as usize - 1] == b'\n')
            })
            .filter_map(|d| text.get(range(d.at)))
            .collect();
        let mut end = 0;
        for node in root.descendants() {
            if node.start_byte() < end || node.is_missing() {
                continue;
            }
            if !matches!(
                node.k(),
                Kind::String | Kind::MultilineString | Kind::LineComment | Kind::DocComment
            ) && node.children().next().is_some()
            {
                continue;
            }
            let start = end;
            let annotation = node.k() == Kind::TypeVariable
                && node
                    .parent()
                    .is_some_and(|p| p.k() == Kind::Annotation && p.start_position().column > 0);
            let stop = if annotation || node.is_error() {
                node.end_byte()
            } else {
                node.start_byte()
            };
            end = node.end_byte();
            let Some(gap) = text.get(start..stop) else {
                continue;
            };
            if gap.contains(['"', '#', '\''])
                || gap.contains("<-")
                || text[..start].ends_with(['"', '\''])
            {
                continue;
            }
            for (offset, word) in syntax::words(gap) {
                let site = start + offset;
                if values.contains(word)
                    && !text[..site].ends_with('.')
                    && !text[site + word.len()..].starts_with(':')
                    && is_said.binary_search(&(site as u32)).is_err()
                {
                    out.open(site..site + word.len());
                }
            }
        }
    }
    let mut cut = std::mem::take(&mut reader.cut);
    cut.sort_unstable();
    let mut cut = cut.into_iter().peekable();
    let mut cut_end = 0;
    // Project lookup excludes function-local declarations.
    let local = defined.iter().filter_map(|defined| {
        let sort = match (defined.id, defined.kind) {
            (Id::Key(_) | Id::Outside | Id::Site(_), _) => return None,
            (_, SymbolKind::Method) => Sort::Method,
            (_, SymbolKind::Field) => Sort::Field,
            (_, SymbolKind::EnumMember) => Sort::Tag,
            (_, SymbolKind::TypeAlias | SymbolKind::Enum | SymbolKind::Struct) => Sort::Type,
            _ => return None,
        };
        Some((sort, Name::of(text.get(range(defined.at))?)))
    });
    let local: FxHashSet<_> = local.collect();
    names(root, &reader, &mut |at, sort| {
        while let Some((_, end)) = cut.next_if(|(start, _)| *start <= at.0) {
            cut_end = cut_end.max(end);
        }
        if is_said.binary_search(&at.0).is_ok() || reader.legacy_locals.contains(&at) {
            return;
        }
        let exists = |sort| {
            let name = Name::of(text.get(range(at)).unwrap_or(""));
            local.contains(&(sort, name)) || known(at, sort).is_none_or(|known| known.exists)
        };
        let is_known = at.0 < cut_end || sort.is_none_or(exists);
        match is_known {
            true => out.open(range(at)),
            false => out.outside(range(at)),
        }
    });
}

/// Visits names in source order. Parse errors leave the name's kind unknown.
fn names(root: Node<'_>, reader: &Reader<'_, '_, '_>, each: &mut dyn FnMut(At, Option<Sort>)) {
    let mut end = 0;
    let mut broken = 0;
    for node in root.descendants() {
        if node.is_error() {
            broken = broken.max(node.end_byte());
        }
        if node.start_byte() < end {
            continue;
        }
        let readable = |at: At, sort| (at.0 as usize >= broken).then_some(sort);
        let around = node.parent();
        let around_kind = around.map_or(Kind::Other, |around| around.k());
        let sort = match node.k() {
            Kind::Identifier => match around_kind {
                Kind::Variable => {
                    // A legacy `Module.value` can name an ambiguous top-level
                    // value even if no type has a method with that name.
                    let has_type = !reader.is_legacy
                        && around.is_some_and(|around| around.parts().count() > 1);
                    if has_type { Sort::Method } else { Sort::Value }
                }
                Kind::Tag => {
                    let around = around.and_then(|around| around.parent());
                    match around.map_or(Kind::Other, |around| around.k()) {
                        // `Type.{ … }` and `Type.(…)`
                        Kind::NominalValue
                        | Kind::NominalRecord
                        | Kind::NominalPattern
                        | Kind::NominalRecordPattern => Sort::Type,
                        _ => Sort::Tag,
                    }
                }
                Kind::FieldAccess => {
                    let is_called =
                        around.is_some_and(|around| around.field_name() == Some("caller"));
                    if is_called { Sort::Method } else { Sort::Field }
                }
                Kind::WhereTarget => Sort::Method,
                _ => Sort::Value,
            },
            Kind::FieldName => Sort::Field,
            Kind::Module => Sort::Type,
            Kind::ConcreteType | Kind::RecordBuilder | Kind::LiteralSuffix => {
                end = node.end_byte();
                if let Some(dot) = read::builder_dot(node) {
                    each(dot, None);
                }
                for (_, at) in reader.words(node) {
                    each(at, readable(at, Sort::Type));
                }
                continue;
            }
            Kind::SuffixedNumber => {
                let words = reader.words(node);
                let last = words.last().filter(|(_, at)| {
                    let text = reader.text.get(range(*at));
                    text.is_some_and(|text| text.starts_with(char::is_uppercase))
                });
                if let Some((_, at)) = last {
                    each(*at, readable(*at, Sort::Type));
                }
                continue;
            }
            Kind::TagType => {
                let at = read::tag_at(node, reader.text);
                each(at, readable(at, Sort::Tag));
                continue;
            }
            Kind::Targets => {
                end = node.end_byte();
                continue;
            }
            _ => continue,
        };
        let at = read::at(node);
        each(at, readable(at, sort));
    }
}
