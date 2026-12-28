//! Expected links next to the code.

use std::collections::BTreeMap;

use frigg_scip::check::{self, Texts};
use frigg_scip_php::Php;

/// Resolves a project and compares every line that ends with `//=` with what is behind that: the
/// symbols of all names on the line, but not those of variables and of what the line declares.
/// `name?` is an open name, and `|` stands between several symbols of one name. Lines of templates end
/// with `{{--= ... --}}`.
#[track_caller]
pub fn expect(files: &[(&str, &str)]) {
    let texts = files.iter().map(|(path, text)| {
        match path.ends_with(".blade.php") || path.ends_with(".json") {
            true => ((*path).to_owned(), (*text).to_owned()),
            false => ((*path).to_owned(), format!("<?php\n{text}")),
        }
    });
    let texts = texts.collect::<Texts>();
    let run = check::run(&Php, &texts, None);
    let mut count = 0;
    let mut wrong = String::new();
    for (path, text) in &texts {
        let Some(document) = run.documents.get(path) else {
            continue;
        };
        let mut lines = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
        for occurrence in document.occurrences.iter().filter(|one| !one.is_definition) {
            let symbol = &document.symbols[occurrence.symbol as usize];
            let name = match symbol.strip_prefix("frigg php . . ") {
                Some(name) => name.to_owned(),
                None => match symbol.strip_prefix("frigg open php . ") {
                    Some(name) => name.trim_end_matches('.').to_owned() + "?",
                    None => continue,
                },
            };
            let line = lines
                .entry(occurrence.place.start_line as usize)
                .or_default();
            line.entry(occurrence.place).or_default().push(name);
        }
        for (number, line) in text.lines().enumerate() {
            let of_template = line.split_once("{{--=");
            let Some((code, wanted)) = of_template.or_else(|| line.split_once("//=")) else {
                continue;
            };
            let wanted = wanted.trim_end_matches("--}}");
            count += 1;
            let names = lines
                .remove(&number)
                .unwrap_or_default()
                .into_values()
                .map(|mut names| {
                    names.sort();
                    names.join("|")
                });
            let found = names.collect::<Vec<_>>().join(" ");
            if found != wanted.trim() {
                wrong += &format!(
                    "{path}: {}\n   is {found}\n  not {}\n",
                    code.trim(),
                    wanted.trim()
                );
            }
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
    assert!(count > 0, "nothing is expected");
}
