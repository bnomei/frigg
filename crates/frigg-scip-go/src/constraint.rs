//! Which files belong together, by their build constraints and names.
//!
//! A package is not one set of files. It is another one for every system and every set of build
//! tags, and a name can be declared in several of these sets. So every file is resolved in one
//! [`World`]: the first system, in the order of [`SYSTEMS`], for which the file is built.

use std::collections::BTreeMap;

use crate::RELEASE;

/// Systems in the order in which they are tried. Linux on x86-64 comes first, so a name with a
/// declaration for each system leads to the one for Linux, unless the file is for another system.
const SYSTEMS: &[(&str, &str)] = &[
    ("linux", "amd64"),
    ("darwin", "arm64"),
    ("windows", "amd64"),
    ("linux", "arm64"),
    ("darwin", "amd64"),
    ("windows", "arm64"),
    ("freebsd", "amd64"),
    ("linux", "386"),
    ("linux", "arm"),
    ("linux", "loong64"),
    ("linux", "mips"),
    ("linux", "mips64"),
    ("linux", "mips64le"),
    ("linux", "mipsle"),
    ("linux", "ppc64"),
    ("linux", "ppc64le"),
    ("linux", "riscv64"),
    ("linux", "s390x"),
    ("windows", "386"),
    ("windows", "arm"),
    ("freebsd", "386"),
    ("freebsd", "arm"),
    ("freebsd", "arm64"),
    ("freebsd", "riscv64"),
    ("netbsd", "amd64"),
    ("netbsd", "386"),
    ("netbsd", "arm"),
    ("netbsd", "arm64"),
    ("openbsd", "amd64"),
    ("openbsd", "386"),
    ("openbsd", "arm"),
    ("openbsd", "arm64"),
    ("openbsd", "mips64"),
    ("openbsd", "ppc64"),
    ("openbsd", "riscv64"),
    ("dragonfly", "amd64"),
    ("solaris", "amd64"),
    ("illumos", "amd64"),
    ("aix", "ppc64"),
    ("android", "arm64"),
    ("android", "386"),
    ("android", "amd64"),
    ("android", "arm"),
    ("ios", "arm64"),
    ("ios", "amd64"),
    ("darwin", "386"),
    ("darwin", "arm"),
    ("plan9", "amd64"),
    ("plan9", "386"),
    ("plan9", "arm"),
    ("js", "wasm"),
    ("wasip1", "wasm"),
    ("zos", "s390x"),
    // Names of files know these, but no released Go builds for them.
    ("aix", "ppc"),
    ("hurd", "amd64"),
    ("nacl", "amd64p32"),
    ("linux", "armbe"),
    ("linux", "arm64be"),
    ("linux", "mips64p32"),
    ("linux", "mips64p32le"),
    ("linux", "ppc"),
    ("linux", "riscv"),
    ("linux", "s390"),
    ("linux", "sparc"),
    ("linux", "sparc64"),
];

const NO_UNIX: &[&str] = &["js", "nacl", "plan9", "wasip1", "windows", "zos"];

/// Longer constraints are not read.
const MAX_LENGTH: usize = 4_096;
const MAX_DEPTH: u32 = 50;

/// How many steps it can take to find the tags for a constraint, for every part of it and at least.
const STEPS_PER_TERM: usize = 20;
const MIN_STEPS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    /// Something that the system decides.
    System(Box<str>),
    /// Something that somebody sets for a build.
    Tag(Box<str>),
    Not(Box<Term>),
    All(Vec<Term>),
    Any(Vec<Term>),
}

/// When a file is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Constraint {
    term: Term,
    /// How many parts it has.
    pub size: usize,
    /// False if it is too long, or no constraint.
    is_known: bool,
}

/// A system with the build tags that are not as usual.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct World {
    system: usize,
    /// Sorted.
    tags: Vec<(Box<str>, bool)>,
}

impl World {
    pub(crate) const USUAL: Self = Self {
        system: 0,
        tags: Vec::new(),
    };

    /// Whether files are only built by themselves, for example with `go run`.
    pub(crate) fn is_ignored(&self) -> bool {
        self.is_on("ignore")
    }

    fn is_on(&self, tag: &str) -> bool {
        let found = self.tags.binary_search_by(|(own, _)| (**own).cmp(tag));
        found.map_or(is_usual(tag), |found| self.tags[found].1)
    }
}

impl Term {
    fn of(tag: &str) -> Self {
        let is_system = matches!(tag, "gc" | "gccgo" | "unix")
            || tag.starts_with("go1.")
            || SYSTEMS.iter().any(|(os, arch)| *os == tag || *arch == tag);
        match is_system {
            true => Self::System(tag.into()),
            false => Self::Tag(tag.into()),
        }
    }
}

/// Whether a system has something that a constraint calls so.
fn has_system(tag: &str, (os, arch): (&str, &str)) -> bool {
    match (tag, os) {
        ("gc", _) | ("linux", "android") | ("solaris", "illumos") | ("darwin", "ios") => true,
        ("unix", _) => !NO_UNIX.contains(&os),
        _ => match tag.strip_prefix("go1.") {
            Some(version) => version
                .parse()
                .is_ok_and(|version: u32| version <= *RELEASE),
            None => tag == os || tag == arch,
        },
    }
}

/// Whether a tag is on when nobody sets it. The experiments are what `go list` prints for the
/// [`RELEASE`] of Go.
fn is_usual(tag: &str) -> bool {
    match tag.strip_prefix("goexperiment.") {
        Some(experiment) => matches!(
            experiment,
            "dwarf5"
                | "greenteagc"
                | "jsonv2"
                | "randomizedheapbase64"
                | "regabiargs"
                | "regabiwrappers"
                | "sizespecializedmalloc"
        ),
        None => matches!(tag, "cgo" | "amd64.v1"),
    }
}

struct Reader<'a> {
    rest: &'a str,
    size: usize,
    depth: u32,
}

impl Reader<'_> {
    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        let rest = self.rest.strip_prefix(token);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn any(&mut self) -> Option<Term> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut terms = vec![self.all()?];
        while self.eat("||") {
            terms.push(self.all()?);
        }
        self.depth -= 1;
        Some(Term::Any(terms))
    }

    fn all(&mut self) -> Option<Term> {
        let mut terms = vec![self.not()?];
        while self.eat("&&") {
            terms.push(self.not()?);
        }
        Some(Term::All(terms))
    }

    fn not(&mut self) -> Option<Term> {
        self.size += 1;
        let mut is_not = false;
        while self.eat("!") {
            is_not = !is_not;
        }
        let term = if self.eat("(") {
            let term = self.any()?;
            self.eat(")").then_some(term)?
        } else {
            let is_part = |byte: char| byte.is_alphanumeric() || matches!(byte, '_' | '.');
            let end = self.rest.find(|byte| !is_part(byte));
            let (tag, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
            self.rest = rest;
            (!tag.is_empty()).then(|| Term::of(tag))?
        };
        Some(match is_not {
            true => Term::Not(Box::new(term)),
            false => term,
        })
    }
}

/// Reads `// +build` lines: all of them have to hold, for each one of its words, and for a word
/// all of its parts between commas.
fn old_constraint(text: &str) -> Vec<Term> {
    let part = |part: &str| match part.strip_prefix('!') {
        Some(tag) => Term::Not(Box::new(Term::of(tag))),
        None => Term::of(part),
    };
    let word = |word: &str| Term::All(word.split(',').map(part).collect());
    let lines = text.lines();
    lines
        .map(|line| Term::Any(line.split_whitespace().map(word).collect()))
        .collect()
}

/// The part of a constraint that comes from the name of a file, such as `poll_linux_arm64.go`.
/// Two files with the same end and the same text have the same constraint.
pub(crate) fn name_tags(path: &str) -> (&str, &str) {
    let name = path.rsplit('/').next().unwrap_or(path);
    // Only the part before the first `.` counts, so `x_windows.gen.go` is for Windows.
    let name = name.split('.').next().unwrap_or(name);
    let name = name.strip_suffix("_test").unwrap_or(name);
    // What comes before the first `_` never counts.
    let Some((_, rest)) = name.split_once('_') else {
        return ("", "");
    };
    let (before, last) = match rest.rsplit_once('_') {
        Some((before, last)) => (before.rsplit('_').next().unwrap_or(""), last),
        None => ("", rest),
    };
    let is_os = |name: &str| SYSTEMS.iter().any(|system| system.0 == name);
    let is_arch = |name: &str| SYSTEMS.iter().any(|system| system.1 == name);
    match (is_os(last), is_arch(last)) {
        (true, _) => (last, ""),
        (_, true) if is_os(before) => (before, last),
        (_, true) => ("", last),
        _ => ("", ""),
    }
}

impl Constraint {
    /// Reads the constraint of a file from the comments before its package and from its name.
    pub(crate) fn new(text: &str, (os, arch): (&str, &str)) -> Self {
        let mut terms = Vec::new();
        for tag in [os, arch] {
            if !tag.is_empty() {
                terms.push(Term::System(tag.into()));
            }
        }
        let mut size = terms.len() + 1;
        let mut is_known = text.len() <= MAX_LENGTH;
        if !is_known {
            // Nothing of it is read.
        } else if let Some(new) = text.strip_prefix("//go:build ") {
            let mut reader = Reader {
                rest: new,
                size: 0,
                depth: 0,
            };
            let term = reader.any().filter(|_| {
                let rest = reader.rest.trim_start();
                rest.is_empty() || rest.starts_with("//")
            });
            size += reader.size;
            is_known = term.is_some();
            terms.extend(term);
        } else {
            size += text.len() / 2;
            terms.extend(old_constraint(text));
        }
        Self {
            term: Term::All(terms),
            size,
            is_known,
        }
    }

    /// Whether a file with this constraint is certainly built in a world.
    pub(crate) fn holds(&self, world: &World) -> bool {
        /// It cannot go deeper than what [`Reader`] has read.
        fn holds(term: &Term, world: &World) -> bool {
            match term {
                Term::System(tag) => has_system(tag, SYSTEMS[world.system]),
                Term::Tag(tag) => world.is_on(tag),
                Term::Not(term) => !holds(term, world),
                Term::All(terms) => terms.iter().all(|term| holds(term, world)),
                Term::Any(terms) => terms.iter().any(|term| holds(term, world)),
            }
        }
        self.is_known && holds(&self.term, world)
    }

    /// Whether a file with this constraint is built together with one that has the `other`, whatever
    /// that says.
    pub(crate) fn is_always_with(&self, other: &Self) -> bool {
        let is_empty = matches!(&self.term, Term::All(terms) if terms.is_empty());
        self.is_known && other.is_known && (is_empty || self.term == other.term)
    }

    /// The world in which a file with this constraint is looked at. `None` if there is none, or
    /// nobody knows which one.
    pub(crate) fn world(&self) -> Option<World> {
        if !self.is_known {
            return None;
        }
        let mut usual = (0..SYSTEMS.len()).map(|system| World {
            system,
            ..World::USUAL
        });
        if let Some(world) = usual.find(|world| self.holds(world)) {
            return Some(world);
        }
        let mut search = Search {
            system: 0,
            steps: MIN_STEPS + self.size * STEPS_PER_TERM,
        };
        for system in 0..SYSTEMS.len() {
            search.system = system;
            if let Some(tags) = search.solve(vec![(&self.term, true)], BTreeMap::new()) {
                let tags = tags.into_iter();
                let tags = tags.filter(|(tag, is_on)| *is_on != is_usual(tag));
                // The tree already has them in order.
                let tags = tags.map(|(tag, is_on)| (tag.into(), is_on)).collect();
                return Some(World { system, tags });
            }
            if search.steps == 0 {
                break;
            }
        }
        None
    }
}

/// Looks for build tags with which all goals are true or false as wanted.
struct Search {
    system: usize,
    /// How many are left.
    steps: usize,
}

impl Search {
    fn spend(&mut self, steps: usize) -> Option<()> {
        let left = self.steps.checked_sub(steps);
        self.steps = left.unwrap_or(0);
        left.map(|_| ())
    }

    /// Every call from itself takes steps, so there are not many inside of each other.
    fn solve<'c>(
        &mut self,
        mut goals: Vec<(&'c Term, bool)>,
        mut tags: BTreeMap<&'c str, bool>,
    ) -> Option<BTreeMap<&'c str, bool>> {
        while let Some((term, is_wanted)) = goals.pop() {
            self.spend(1)?;
            match term {
                Term::System(tag) => {
                    if has_system(tag, SYSTEMS[self.system]) != is_wanted {
                        return None;
                    }
                }
                Term::Tag(tag) => {
                    if *tags.entry(tag).or_insert(is_wanted) != is_wanted {
                        return None;
                    }
                }
                Term::Not(term) => goals.push((term, !is_wanted)),
                Term::All(terms) | Term::Any(terms) => {
                    if matches!(term, Term::All(_)) == is_wanted || terms.len() == 1 {
                        goals.extend(terms.iter().map(|term| (term, is_wanted)));
                        continue;
                    }
                    return terms.iter().find_map(|term| {
                        self.spend(20 + goals.len() + tags.len())?;
                        let mut goals = goals.clone();
                        goals.push((term, is_wanted));
                        self.solve(goals, tags.clone())
                    });
                }
            }
        }
        Some(tags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(text: &str, path: &str) -> Option<(&'static str, &'static str, String)> {
        let world = Constraint::new(text, name_tags(path)).world()?;
        let (os, arch) = SYSTEMS[world.system];
        let tags = world.tags.iter();
        let tags = tags.map(|(tag, is_on)| format!("{}{tag}", if *is_on { "" } else { "!" }));
        Some((os, arch, tags.collect::<Vec<_>>().join(" ")))
    }

    #[test]
    fn a_file_is_looked_at_on_the_first_system_that_builds_it() {
        let cases = [
            ("", "a.go", ("linux", "amd64", "")),
            ("", "linux.go", ("linux", "amd64", "")),
            ("", "x/poll_windows.go", ("windows", "amd64", "")),
            ("", "poll_windows_test.go", ("windows", "amd64", "")),
            ("", "poll_windows.gen.go", ("windows", "amd64", "")),
            ("", "poll.v2_windows.go", ("linux", "amd64", "")),
            ("", "poll_linux_arm64.go", ("linux", "arm64", "")),
            ("", "asm_s390x.go", ("linux", "s390x", "")),
            ("//go:build !linux", "a.go", ("darwin", "arm64", "")),
            ("//go:build unix && !linux", "a.go", ("darwin", "arm64", "")),
            ("//go:build !cgo", "a.go", ("linux", "amd64", "!cgo")),
            (
                "//go:build goexperiment.jsonv2",
                "a.go",
                ("linux", "amd64", ""),
            ),
            (
                "//go:build e2e && (windows || x)",
                "a.go",
                ("linux", "amd64", "e2e x"),
            ),
            ("//go:build ignore", "a.go", ("linux", "amd64", "ignore")),
            ("//go:build !go1.99", "a.go", ("linux", "amd64", "")),
            (
                "//go:build !go1.21 || freebsd",
                "a.go",
                ("freebsd", "amd64", ""),
            ),
            (
                "darwin freebsd,!cgo\n!arm64",
                "a.go",
                ("darwin", "amd64", ""),
            ),
        ];
        for (text, path, (os, arch, tags)) in cases {
            let expected = Some((os, arch, tags.to_owned()));
            assert_eq!(world(text, path), expected, "{text} {path}");
        }
        assert_eq!(world("//go:build (", "a.go"), None);
        assert_eq!(world("//go:build !go1.21", "a.go"), None);
        assert_eq!(world("//go:build go1.99", "a.go"), None);
        assert_eq!(world("//go:build windows", "a_linux.go"), None);
    }
}
