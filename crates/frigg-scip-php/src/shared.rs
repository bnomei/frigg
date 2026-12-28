//! Variables that something else can change, because there is a reference to them.

use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::body::Body;
use crate::flow::{ANY_PROPERTY, VARIABLE};
use crate::lower::variable;
use crate::syntax::{Kind, NodeExt};
use crate::types::Ty;

/// What it takes to change a variable of a group, in steps of the budget.
const CHANGE: usize = 8 * VARIABLE;

/// Variables that can be the same, or of which one can be a part of the other.
#[derive(Debug)]
struct Group {
    names: Vec<Box<str>>,
    /// What code elsewhere can put into them whenever it runs, or `Never` if none can reach them.
    outside: Ty,
    ways: Ways,
}

/// What the references of a group lead through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Ways {
    /// Whether one leads to something inside of a variable, such as an element of an array.
    has_inner: bool,
    /// Whether one leads to a property.
    has_property: bool,
    /// Whether one is where nobody looks for it, so that nothing is known about the variables.
    is_lost: bool,
}

/// The variables of a function to which there are references. Once two can be the same, that stays
/// so until the end of the function.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    numbers: FxHashMap<Box<str>, usize>,
    groups: Vec<Group>,
    /// How often there was something new.
    pub changes: usize,
}

/// Where a reference leads.
struct Place<'t> {
    /// The variable that it is or that has it inside. An object has its properties in one place,
    /// whatever variable it is in.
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

    /// Notes that some variables can be the same, and what code elsewhere can put into them.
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

    /// Makes one group of two and returns its number.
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

    /// Notes that code elsewhere can put values of a type into a variable.
    pub(crate) fn add_outside(&mut self, name: &str, outside: &Ty) {
        self.add(&[name], outside, Ways::default());
    }

    /// Says what a variable is, whoever puts something into it.
    pub(crate) fn declare(&mut self, name: &str, ty: &Ty) {
        if let Some(number) = self.numbers.get(name) {
            let group = &mut self.groups[*number];
            group.outside = ty.clone();
            group.ways.is_lost = false;
        }
    }
}

impl Body<'_, '_, '_> {
    /// Notes that code elsewhere can put values of a type into a variable.
    pub(crate) fn share(&mut self, name: &str, outside: &Ty) {
        self.frame.shared.add_outside(name, outside);
    }

    /// Notes that there is a reference to a place from somewhere that is not known.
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

    /// Follows the way to a place back to the variable at its start.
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

    /// Notes that places are the same from now on. With `true`, what is inside of a place is meant,
    /// as in `foreach ($place as &$value)`.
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

    /// Notes the references in the target of an assignment or loop that takes apart what is in
    /// `value`.
    pub(crate) fn refer_parts(&mut self, target: Node<'_>, value: Node<'_>) {
        for part in target.descendants() {
            if part.k() == Kind::ByRef
                && let Some(inner) = part.parts().into_iter().next()
            {
                self.refer([(inner, false), (value, true)]);
            }
        }
    }

    /// The type of a place without what the code has found out about it.
    fn declared_type(&mut self, place: Node<'_>) -> Ty {
        let flow = self.flow.clone();
        self.flow.forget_paths();
        self.dry += 1;
        let ty = self.expr(place);
        self.dry -= 1;
        self.flow = flow;
        ty
    }

    /// Something was put into a variable, so that any other one with a reference to the same place
    /// can have it too.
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

    /// Whether the code runs outside of any function, where all variables are global.
    pub(crate) fn is_outside(&self) -> bool {
        self.nesting == 0 && self.frame.variables.len() == 1
    }

    /// Code elsewhere runs now. It can change what it has a reference to.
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

    /// Remembers what is in a variable or property from now on.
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
