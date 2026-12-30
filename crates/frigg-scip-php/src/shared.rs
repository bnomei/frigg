//! Track PHP reference aliases and invalidate types after local and external writes.

use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::body::Body;
use crate::flow::{ANY_PROPERTY, VARIABLE};
use crate::lower::variable;
use crate::syntax::{Kind, NodeExt};
use crate::types::Ty;

const CHANGE: usize = 8 * VARIABLE;

#[derive(Debug)]
struct Group {
    names: Vec<Box<str>>,
    /// Possible external writes; `Never` means the group is unreachable from outside.
    outside: Ty,
    ways: Ways,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Ways {
    /// A reference can target a nested value, e.g. an array element.
    has_inner: bool,
    has_property: bool,
    /// An untracked reference may overwrite the group.
    is_lost: bool,
}

/// Possible aliases remain grouped until the end of the function.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    numbers: FxHashMap<Box<str>, usize>,
    groups: Vec<Group>,
    /// Change counter used to detect convergence during loop inference.
    pub changes: usize,
}

struct Place<'t> {
    /// Several variables can reference the same object's property, so it has no unique root.
    root: Option<&'t str>,
    ways: Ways,
}

impl Shared {
    fn group(&self, name: &str) -> Option<&Group> {
        self.groups.get(*self.numbers.get(name)?)
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.numbers.contains_key(name)
    }

    fn is_lost(&self, name: &str) -> bool {
        self.group(name).is_some_and(|group| group.ways.is_lost)
    }

    fn add(&mut self, names: &[&str], outside: &Ty, ways: Ways) {
        let mut own = None;
        for name in names {
            let at = match self.numbers.get(*name) {
                Some(at) => *at,
                None => {
                    self.changes += 1;
                    self.numbers.insert((*name).into(), self.groups.len());
                    self.groups.push(Group {
                        names: vec![(*name).into()],
                        outside: Ty::Never,
                        ways: Ways::default(),
                    });
                    self.groups.len() - 1
                }
            };
            own = Some(own.map_or(at, |own| self.unite(own, at)));
        }
        if let Some(own) = own {
            self.widen(own, outside, ways);
        }
    }

    fn widen(&mut self, at: usize, outside: &Ty, ways: Ways) {
        let group = &mut self.groups[at];
        let old = (group.outside.clone(), group.ways);
        group.outside = old.0.clone().or(outside.clone());
        group.ways = Ways {
            has_inner: old.1.has_inner || ways.has_inner,
            has_property: old.1.has_property || ways.has_property,
            is_lost: old.1.is_lost || ways.is_lost,
        };
        self.changes += usize::from(old != (group.outside.clone(), group.ways));
    }

    fn unite(&mut self, one: usize, other: usize) -> usize {
        if one == other {
            return one;
        }
        self.changes += 1;
        let is_larger = self.groups[one].names.len() >= self.groups[other].names.len();
        let (large, small) = if is_larger {
            (one, other)
        } else {
            (other, one)
        };
        let names = std::mem::take(&mut self.groups[small].names);
        for name in &names {
            if let Some(number) = self.numbers.get_mut(name) {
                *number = large;
            }
        }
        self.groups[large].names.extend(names);
        let (outside, ways) = (self.groups[small].outside.clone(), self.groups[small].ways);
        self.widen(large, &outside, ways);
        large
    }

    pub(crate) fn add_outside(&mut self, name: &str, outside: &Ty) {
        self.add(&[name], outside, Ways::default());
    }

    /// An explicit declaration constrains external writes to the whole alias group.
    pub(crate) fn declare(&mut self, name: &str, ty: &Ty) {
        if let Some(number) = self.numbers.get(name) {
            let group = &mut self.groups[*number];
            group.outside = ty.clone();
            group.ways.is_lost = false;
        }
    }
}

impl Body<'_, '_, '_> {
    pub(crate) fn share(&mut self, name: &str, outside: &Ty) {
        self.frame.shared.add_outside(name, outside);
    }

    /// An escaped reference permits untracked writes to its root variable.
    pub(crate) fn lose(&mut self, place: Node<'_>) {
        let source = self.source;
        let place = self.place(place, source);
        if let Some(root) = place.root {
            let ways = Ways {
                is_lost: true,
                ..place.ways
            };
            self.frame.shared.add(&[root], &Ty::Unknown, ways);
        }
    }

    fn place<'s>(&self, mut node: Node<'_>, source: &'s str) -> Place<'s> {
        let mut ways = Ways::default();
        let mut root = None;
        while self.view.budget.spend(1) {
            let next = match node.k() {
                Kind::VariableName => {
                    root = variable(node, source);
                    ways.has_property |= root.is_none_or(|root| root == "GLOBALS");
                    root = root.filter(|root| !matches!(*root, "this" | "GLOBALS"));
                    None
                }
                Kind::Parenthesized => node.parts().into_iter().next(),
                Kind::Subscript => {
                    ways.has_inner = true;
                    node.parts().into_iter().next()
                }
                _ => {
                    ways.has_property = true;
                    None
                }
            };
            match next {
                Some(next) => node = next,
                None => break,
            }
        }
        Place { root, ways }
    }

    /// A true flag aliases an element of that operand, as in `foreach ($place as &$value)`.
    pub(crate) fn refer(&mut self, places: [(Node<'_>, bool); 2]) {
        let source = self.source;
        let mut names = Vec::new();
        let mut all = Ways::default();
        let mut outside = Ty::Never;
        for (node, is_inside) in places {
            let Place { root, ways } = self.place(node, source);
            names.extend(root);
            all.has_inner |= ways.has_inner || is_inside;
            all.has_property |= ways.has_property;
            if ways.has_property {
                let mut ty = self.declared_type(node);
                if is_inside {
                    ty = self.infer.iterated(&ty).1;
                }
                outside = outside.or(self.settled(&ty));
            }
        }
        self.frame.shared.add(&names, &outside, all);
    }

    /// Track references introduced by destructuring assignments and loop targets.
    pub(crate) fn refer_parts(&mut self, target: Node<'_>, value: Node<'_>) {
        for part in target.descendants() {
            if part.k() == Kind::ByRef
                && let Some(inner) = part.parts().into_iter().next()
            {
                self.refer([(inner, false), (value, true)]);
            }
        }
    }

    /// Read the declared type without path refinements or duplicate links.
    fn declared_type(&mut self, place: Node<'_>) -> Ty {
        let flow = self.flow.clone();
        self.flow.forget_paths();
        self.dry += 1;
        let ty = self.expr(place);
        self.dry -= 1;
        self.flow = flow;
        ty
    }

    /// Widen possible aliases after a write; nested references can invalidate the whole value.
    pub(crate) fn change_others(&mut self, name: &str, ty: &Ty) {
        let Some(group) = self.frame.shared.group(name) else {
            return;
        };
        if !self
            .view
            .budget
            .spend(group.names.len() * (CHANGE + ty.work()))
        {
            return self.forget_variables();
        }
        let ways = group.ways;
        let others = group.names.iter().filter(|other| ***other != *name);
        for other in others.cloned().collect::<Vec<_>>() {
            let known = self.flow.get(&other).cloned();
            let new = match known.filter(|_| !ways.has_inner) {
                Some(known) => known.or(ty.clone()),
                None => Ty::Unknown,
            };
            self.put(&other, new);
        }
        if ways.has_property {
            self.put(ANY_PROPERTY, Ty::Unknown);
        }
    }

    pub(crate) fn is_outside(&self) -> bool {
        self.nesting == 0 && self.frame.variables.len() == 1
    }

    /// Apply possible external writes when control passes to other code.
    pub(crate) fn run_elsewhere(&mut self) {
        let groups = self.frame.shared.groups.iter();
        let groups = groups.filter(|group| group.outside != Ty::Never);
        let mut changed = Vec::new();
        for group in groups {
            let work = group.names.len() * (CHANGE + group.outside.work());
            if !self.view.budget.spend(work) {
                return self.forget_variables();
            }
            for name in &group.names {
                if let Some(known) = self.flow.get(name) {
                    let ty = known.clone().or(group.outside.clone());
                    changed.push((name.clone(), ty));
                }
            }
        }
        for (name, ty) in changed {
            self.notice(&name, ty);
        }
    }

    pub(crate) fn put(&mut self, name: &str, mut ty: Ty) {
        if self.frame.shared.is_lost(name) {
            ty = Ty::Unknown;
        }
        if let Some(captured) = self.frame.captured.get_mut(name) {
            *captured = std::mem::replace(captured, Ty::Never).or(ty.clone());
        }
        self.notice(name, ty);
    }
}
