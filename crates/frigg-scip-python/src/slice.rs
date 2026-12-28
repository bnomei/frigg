//! Keeps of the code of a file what other files can notice.
//!
//! The result says what every module, class and function hands out: its variables, attributes and
//! results, and the statements that decide about them. A changed line that has no part in this
//! leaves the result as it is, and so do comments and moved code.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::code::{
    Argument, At, Chain, FileCode, Flags, ImportPath, NONE, Op, Patch, Place, Scope, ScopeKind,
    VariableKind,
};
use crate::lower::Lowered;

/// Gives names and arguments new numbers in the order of their use.
#[derive(Default)]
struct Renumber<'a> {
    from: Option<&'a FileCode>,
    names: FxHashMap<u32, u32>,
    /// The objects in the current scope with attributes that are followed.
    places: FxHashSet<Place>,
    out: FileCode,
}

impl Renumber<'_> {
    fn name(&mut self, name: u32) -> u32 {
        let Some(text) = self.from.and_then(|from| from.names.get(name as usize)) else {
            return NONE;
        };
        let names = &mut self.out.names;
        *self.names.entry(name).or_insert_with(|| {
            names.push(text.clone());
            names.len() as u32 - 1
        })
    }

    fn place(&mut self, place: Option<Place>) -> Option<Place> {
        let place = place.filter(|place| self.places.contains(place))?;
        Some(match place {
            Place::Name(name) => Place::Name(self.name(name)),
            _ => place,
        })
    }

    /// The same step without places in the text.
    fn op(&mut self, op: Op) -> Op {
        let at = At::NONE;
        match op {
            Op::Local { variable, .. } => Op::Local { variable, at },
            Op::Outer {
                scope, variable, ..
            } => Op::Outer {
                scope,
                variable,
                at,
            },
            Op::Global { name, .. } => Op::Global {
                name: self.name(name),
                at,
            },
            Op::Previous { scope, .. } => Op::Previous { scope, at },
            Op::Attr { name, chain, .. } => Op::Attr {
                name: self.name(name),
                at,
                chain,
            },
            Op::Call {
                first,
                count,
                place,
            } => {
                let from = self.from.map_or(&[][..], |from| &from.arguments);
                let all = from.get(first as usize..).unwrap_or(&[]);
                let first = self.out.arguments.len() as u32;
                for argument in all.iter().take(count as usize) {
                    let name = argument.name.map(|name| self.name(name));
                    let place = self.place(argument.place);
                    self.out.arguments.push(Argument {
                        kind: argument.kind,
                        name,
                        at,
                        place,
                    });
                }
                Op::Call {
                    first,
                    count,
                    place: self.place(place),
                }
            }
            Op::Super { .. } => Op::Super { at },
            Op::Store { variable, .. } => Op::Store { variable, at },
            Op::Early {
                scope, variable, ..
            } => Op::Early {
                scope,
                variable,
                at,
            },
            Op::StoreOuter {
                scope, variable, ..
            } => Op::StoreOuter {
                scope,
                variable,
                at,
            },
            Op::StoreSelf {
                variable, chain, ..
            } => Op::StoreSelf {
                variable,
                at,
                chain,
            },
            Op::StoreAttr { name, chain, .. } => Op::StoreAttr {
                name: self.name(name),
                at,
                chain,
            },
            Op::Declare {
                variable,
                has_value,
                ..
            } => Op::Declare {
                variable,
                at,
                has_value,
            },
            Op::DeclareSelf {
                variable,
                has_value,
                ..
            } => Op::DeclareSelf {
                variable,
                at,
                has_value,
            },
            Op::Define {
                scope,
                variable,
                decorators,
                ..
            } => Op::Define {
                scope,
                variable,
                at,
                decorators,
            },
            Op::Import {
                import,
                variable,
                is_first,
                ..
            } => Op::Import {
                import,
                variable,
                at,
                is_first,
            },
            Op::FromImport {
                import,
                name,
                variable,
                ..
            } => Op::FromImport {
                import,
                name: self.name(name),
                name_at: at,
                variable,
                at,
            },
            Op::ClassKeyword { name, .. } => Op::ClassKeyword {
                name: self.name(name),
                at,
            },
            _ => op,
        }
    }
}

/// The variable that a step reads.
fn read_variable(op: Op) -> Option<u32> {
    match op {
        Op::Local { variable, .. } | Op::Narrow { variable, .. } => Some(variable),
        Op::Attr { chain, .. } => chain,
        _ => None,
    }
}

/// The variables of its own scope that a step binds.
fn bound_variable(op: Op) -> Option<u32> {
    match op {
        Op::Store { variable, .. }
        | Op::Declare { variable, .. }
        | Op::Define { variable, .. }
        | Op::Import { variable, .. }
        | Op::FromImport { variable, .. }
        | Op::Forget { variable }
        | Op::Narrow { variable, .. } => Some(variable),
        Op::StoreSelf { chain, .. } | Op::StoreAttr { chain, .. } => chain,
        _ => None,
    }
}

/// Finds the statements that decide about something that others can see.
fn kept_statements(code: &FileCode, scope: &Scope, statements: &[(u32, u32)]) -> Vec<bool> {
    let is_function = matches!(scope.kind, ScopeKind::Function | ScopeKind::Lambda);
    let is_typed = scope.flags.has(Flags::TYPED_RESULT);
    let class = {
        // The class whose attributes `self` has here.
        let mut around = scope;
        while matches!(around.kind, ScopeKind::Function | ScopeKind::Lambda)
            && let Some(next) = code.scopes.get(around.parent as usize)
        {
            around = next;
        }
        around
    };
    let ops = |range: &(u32, u32)| &scope.body[range.0 as usize..range.1 as usize];
    let mut binding = FxHashMap::<u32, Vec<u32>>::default();
    let mut kept = vec![false; statements.len()];
    let mut waiting = Vec::new();
    for (number, range) in statements.iter().enumerate() {
        let mut has_effect = false;
        for op in ops(range) {
            has_effect |= match *op {
                Op::Yield | Op::YieldFrom => !is_typed,
                Op::StoreOuter { .. } | Op::DeclareSelf { .. } | Op::Star { .. } => true,
                Op::StoreSelf { variable, .. } => {
                    let variable = class.variables.get(variable as usize);
                    variable.is_some_and(|variable| !variable.is_declared)
                }
                Op::Define { scope, .. } | Op::Lambda { scope } => {
                    let defined = code.scopes.get(scope as usize);
                    defined.is_some_and(|scope| !scope.early.is_empty())
                }
                _ => false,
            };
            if let Some(variable) = bound_variable(*op) {
                binding.entry(variable).or_default().push(number as u32);
                let variable = scope.variables.get(variable as usize);
                has_effect |= variable.is_some_and(|variable| match is_function {
                    true => variable.is_shared && variable.kind != VariableKind::TypeParameter,
                    false => !variable.kind.is_private() || variable.is_shared,
                });
            }
        }
        let returns = Op::Return { has_value: true };
        has_effect |= !is_typed && scope.body.get(range.1 as usize) == Some(&returns);
        if has_effect {
            kept[number] = true;
            waiting.push(number);
        }
    }
    while let Some(number) = waiting.pop() {
        for op in ops(&statements[number]) {
            let Some(variable) = read_variable(*op) else {
                continue;
            };
            // All that bind it are looked at once.
            for number in binding.remove(&variable).unwrap_or_default() {
                if !std::mem::replace(&mut kept[number as usize], true) {
                    waiting.push(number as usize);
                }
            }
        }
    }
    kept
}

/// A branch or loop around a place.
struct Around {
    /// Where it starts in the result.
    start: usize,
    /// The number of a loop.
    number: Option<u32>,
    /// Something is in it.
    is_useful: bool,
}

fn body(code: &FileCode, scope: &Scope, statements: &[(u32, u32)]) -> Vec<Op> {
    let kept = kept_statements(code, scope, statements);
    let mut loops = FxHashSet::default();
    let out = steps(scope, statements, &kept, &mut loops);
    let is_jump = |op: &Op| matches!(op, Op::Break | Op::Continue);
    match !loops.is_empty() && scope.body.iter().any(is_jump) {
        true => steps(scope, statements, &kept, &mut loops),
        false => out,
    }
}

/// The kept statements with the branches and loops around them, and the steps that leave one of
/// these loops. Adds the loops that are left.
fn steps(
    scope: &Scope,
    statements: &[(u32, u32)],
    kept: &[bool],
    loops: &mut FxHashSet<u32>,
) -> Vec<Op> {
    let mut out = Vec::new();
    let mut around = Vec::<Around>::new();
    let mut next = 0;
    let mut at = 0;
    while at < scope.body.len() {
        if let Some((start, end)) = statements.get(next).copied()
            && start as usize <= at
        {
            if kept[next] {
                out.extend_from_slice(&scope.body[at..end as usize]);
                if let Some(last) = around.last_mut() {
                    last.is_useful = true;
                }
            }
            at = at.max(end as usize);
            next += 1;
            continue;
        }
        let op = scope.body[at];
        at += 1;
        let start = out.len();
        out.push(op);
        match op {
            Op::Split | Op::Loop { .. } | Op::Try => around.push(Around {
                start,
                number: match op {
                    Op::Loop { number, .. } => Some(number),
                    _ => None,
                },
                is_useful: false,
            }),
            Op::Merge { .. } | Op::EndLoop | Op::EndFinally => {
                let Some(ended) = around.pop() else {
                    continue;
                };
                if !ended.is_useful {
                    out.truncate(ended.start);
                    continue;
                }
                loops.extend(ended.number);
                if let Some(parent) = around.last_mut() {
                    parent.is_useful = true;
                }
            }
            Op::Break | Op::Continue => {
                let number = around.iter().rev().find_map(|around| around.number);
                if number.is_some_and(|number| loops.contains(&number))
                    && let Some(last) = around.last_mut()
                {
                    last.is_useful = true;
                }
            }
            Op::Raise { is_abstract } => {
                if let Some(last) = around.last_mut() {
                    last.is_useful |= is_abstract;
                }
            }
            _ => {}
        }
    }
    out
}

/// What others can notice of the code of a file.
pub(crate) fn outline(lowered: &Lowered) -> FileCode {
    let code = &lowered.code;
    let mut to = Renumber {
        from: Some(code),
        ..Renumber::default()
    };
    for (scope, statements) in code.scopes.iter().zip(&lowered.statements) {
        let body = body(code, scope, statements);
        let used = scope.header.iter().chain(&body);
        let used = used.filter_map(|op| bound_variable(*op).or(read_variable(*op)));
        let used = used.filter(|variable| *variable != NONE);
        let used = used.collect::<FxHashSet<_>>();
        let chains = scope.chains.iter();
        let chains = chains.filter(|chain| used.contains(&chain.variable));
        let chains = chains.copied().collect::<Vec<_>>();
        to.places = chains.iter().map(|chain| chain.place).collect();
        let used = used.into_iter().max();
        let header = scope.header.iter().map(|op| to.op(*op)).collect::<Vec<_>>();
        let body = body.into_iter().map(|op| to.op(op)).collect::<Vec<_>>();
        let chains = chains.into_iter().map(|chain| Chain {
            variable: chain.variable,
            place: to.place(Some(chain.place)).unwrap_or(chain.place),
            name: to.name(chain.name),
        });
        let chains = chains.collect();
        let writes = scope.writes.iter().map(|name| to.name(*name)).collect();
        let calls = scope.calls.iter().map(|name| to.name(*name)).collect();
        let mut variables = scope.variables.clone();
        let is_public = |kind: VariableKind, is_shared| !kind.is_private() || is_shared;
        for variable in &mut variables {
            variable.at = At::NONE;
            variable.name = match is_public(variable.kind, variable.is_shared) {
                true => to.name(variable.name),
                false => NONE,
            };
            if variable.name == NONE && variable.kind.is_private() {
                variable.is_assigned = false;
            }
        }
        let public = variables
            .iter()
            .rposition(|variable| is_public(variable.kind, variable.is_shared));
        let length = public.map_or(0, |last| last + 1);
        variables.truncate(length.max(used.map_or(0, |last| last as usize + 1)));
        let name = to.name(scope.name);
        to.out.scopes.push(Scope {
            at: At::NONE,
            name,
            variables,
            parameters: scope.parameters.clone(),
            early: scope.early.clone(),
            chains,
            writes,
            calls,
            header,
            body,
            ..*scope
        });
    }
    for import in &code.imports {
        let parts = import.parts.iter();
        let parts = parts.map(|(name, _)| (to.name(*name), At::NONE)).collect();
        to.out.imports.push(ImportPath {
            level: import.level,
            parts,
        });
    }
    to.out.stars = code.stars.clone();
    to.out.has_open_exports = code.has_open_exports;
    to.out.set_names = code.set_names.iter().map(|name| to.name(*name)).collect();
    for patch in &code.patches {
        let path = patch.path.iter().map(|name| to.name(*name)).collect();
        let name = to.name(patch.name);
        to.out.patches.push(Patch {
            path,
            name,
            ..*patch
        });
    }
    to.out.exports = code.exports.as_ref().map(|names| {
        let names = names.iter().map(|name| to.name(*name));
        names.collect()
    });
    to.out
}
