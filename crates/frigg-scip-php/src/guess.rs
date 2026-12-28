//! Which open places most likely mean the only symbol that has their name.

use std::sync::LazyLock;

use frigg_scip::Guess;
use rustc_hash::FxHashSet;

use crate::LIBRARY;

/// Methods of Laravel and Carbon, see `std/generate-names.php`.
const OF_PACKAGES: &str = include_str!("../std/names.txt");

/// Methods that objects from outside of a project have. `->json()` hardly means the only class of
/// the project with such a method.
static COMMON: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    let declared = LIBRARY.iter().flat_map(|(_, text)| {
        let functions = text.split("function ").skip(1);
        functions.filter_map(|function| Some(function.split_once('(')?.0))
    });
    OF_PACKAGES.lines().chain(declared).collect()
});

/// Whether a place is written like what the symbol is, and with the same letters.
pub(crate) fn is_likely(guess: &Guess<'_>) -> bool {
    let name = guess.written.strip_prefix('$');
    let is_variable = name.is_some();
    if name.unwrap_or(guess.written) != guess.name {
        return false;
    }
    let before = guess.before.trim_end();
    let is_static = before.ends_with("::");
    let is_member = is_static || before.ends_with("->");
    let is_called = guess.after.trim_start().starts_with('(');
    let is_function = guess.symbol.ends_with("().");
    match guess.symbol.rsplit_once('#') {
        // A class.
        Some((_, "")) => !is_member && !is_variable,
        Some(_) if is_function => {
            is_member && is_called && !is_variable && !COMMON.contains(guess.name)
        }
        Some((_, member)) if member.trim_start_matches('`').starts_with('$') => {
            is_member && !is_called && is_variable == is_static
        }
        // A constant or a case.
        Some(_) => is_static && !is_called && !is_variable,
        None => is_function && !is_member && is_called && !is_variable,
    }
}
