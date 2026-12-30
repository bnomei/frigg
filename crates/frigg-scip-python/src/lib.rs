//! Resolves Python names statically from repository sources and bundled standard library stubs.
//!
//! [`lower`] compiles scope headers and bodies to type operations. [`slice`] retains cross-file
//! dependencies. [`project`] resolves imports via [`modules`] and iterates [`machine`] over these
//! summaries. [`resolve`] runs the full programs for each requested file without executing Python.
//!
//! Imports, bases, annotations, assignments and return types can yield several definitions for a
//! name. Links include all known targets. Unresolved names with project candidates stay open.

mod code;
mod infer;
mod lower;
mod machine;
mod modules;
mod names;
mod project;
mod resolve;
mod slice;
mod syntax;
mod types;
mod view;

use frigg_scip::{Budget, Guess, Language, Role, Source, Symbols, View, Writer};

/// Python source, stub and manifest adapter for [`frigg_scip::update`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Python;

macro_rules! library {
    ($($path:literal,)+) => {
        /// A leading `/` distinguishes bundled stubs from repository paths.
        const LIBRARY: &[(&str, &str)] = &[
            $((concat!("/", $path), include_str!(concat!("../library/", $path))),)+
        ];
    };
}

library! {
    "abc.pyi",
    "argparse.pyi",
    "asyncio/__init__.pyi",
    "builtins.pyi",
    "collections/__init__.pyi",
    "collections/abc.pyi",
    "concurrent/__init__.pyi",
    "concurrent/futures/__init__.pyi",
    "contextlib.pyi",
    "contextvars.pyi",
    "copy.pyi",
    "dataclasses.pyi",
    "enum.pyi",
    "functools.pyi",
    "itertools.pyi",
    "types.pyi",
    "typing.pyi",
    "typing_extensions.pyi",
    "unittest/__init__.pyi",
    "unittest/case.pyi",
    "unittest/mock.pyi",
    "weakref.pyi",
}

/// Built-in, file, generator and exception attributes excluded from name-only guesses.
const COMMON_ATTRIBUTES: &str = "\
    aclose add add_note append args as_integer_ratio asend athrow bit_count bit_length buffer \
    c_contiguous capitalize casefold cast center characters_written clear close closed conjugate \
    contiguous copy count decode denominator detach difference difference_update discard encode \
    encoding endswith errno errors expandtabs extend f_contiguous filename filename2 fileno find \
    flush format format_map from_bytes fromhex fromkeys get hex imag index indices insert \
    intersection intersection_update is_integer isalnum isalpha isascii isatty isdecimal isdigit \
    isdisjoint isidentifier islower isnumeric isprintable isspace issubset issuperset istitle \
    isupper items itemsize join keys line_buffering ljust lower lstrip maketrans mode name \
    nbytes ndim newlines numerator obj partition peek pop popitem raw read read1 readable \
    readinto readinto1 readline readlines readonly real reconfigure release remove removeprefix \
    removesuffix replace reverse rfind rindex rjust rpartition rsplit rstrip seek seekable send \
    setdefault shape sort split splitlines start startswith step stop strerror strides strip \
    suboffsets swapcase symmetric_difference symmetric_difference_update tell throw title \
    to_bytes tobytes tolist toreadonly translate truncate union update upper values \
    with_traceback writable write write_through writelines zfill";

impl Language for Python {
    const NAME: &'static str = "python";
    const VERSION: u64 = 3;

    type Facts = code::FileCode;
    type Project = project::Project;
    type Question = view::Question;
    type Answer<'p> = view::Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        let is_code = path.ends_with(".py") || path.ends_with(".pyi");
        match is_code {
            true => Some(Role::Source),
            false => modules::is_manifest(path).then_some(Role::Manifest),
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        LIBRARY
    }

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        let before = guess.before;
        let is_attribute = before.ends_with('.') && !before.trim_start().starts_with("from ");
        is_attribute
            && !COMMON_ATTRIBUTES
                .split(' ')
                .any(|common| common == guess.name)
    }

    /// External-name calibration against Pyright with installed packages and manual review:
    /// 0/1,000 errors in a random sample and 2/720 sampling 60 overlapping names per repository.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<code::FileCode> {
        if self.role(path) == Some(Role::Manifest) {
            return Some(code::FileCode::empty());
        }
        let tree = syntax::parse(text)?;
        let lowered = lower::lower(text, &tree, budget);
        // Truncation can hide declarations, so a partial outline is unsafe to reuse.
        (!lowered.is_cut).then(|| slice::outline(&lowered))
    }

    fn project(
        &self,
        sources: Vec<Source<code::FileCode>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> project::Project {
        project::Project::new(sources, LIBRARY.len(), symbols, budget)
    }

    fn answer<'p>(
        &self,
        project: &'p project::Project,
        question: &view::Question,
        budget: &Budget,
    ) -> Option<view::Answer<'p>> {
        project.answer(*question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        resolve::resolve(path, text, view, out);
    }
}
