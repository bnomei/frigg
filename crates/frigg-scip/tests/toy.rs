//! Tests the crate with a small language, which is an example to start from.

#[path = "toy/language.rs"]
mod language;

use frigg_scip::check::{self, Run, Texts, run};
use language::Toy;

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

fn document(run: &Run, path: &str) -> String {
    run.documents[path].to_string()
}

fn project() -> Texts {
    texts(&[
        ("toy.project", "package shop\n"),
        (
            "app.toy",
            "use shapes\nstart() : Circle\n  do start().grow().label.trim().trim()\n  do missing\n",
        ),
        (
            "shapes.toy",
            "type Shape\n  grow() : Square\ntype Circle : Shape\n  size : Square\ntype Square : Shape\n  label : Text\n",
        ),
        ("notes.txt", "type Nothing\n"),
    ])
}

#[test]
fn names_lead_through_the_files() {
    let run = run(&Toy, &project(), None);
    assert_eq!(run.documents.len(), 2);
    assert_eq!(
        document(&run, "app.toy"),
        "\
1:1-1 = frigg toy shop . `app.toy`/ Module
1:5-11 -> frigg toy shop . `shapes.toy`/
2:1-6 = frigg toy shop . `app.toy`/start(). Function of frigg toy shop . `shapes.toy`/Circle#
2:11-17 -> frigg toy shop . `shapes.toy`/Circle#
3:6-11 -> frigg toy shop . `app.toy`/start().
3:14-18 -> frigg toy shop . `shapes.toy`/Shape#grow().
3:21-26 -> frigg toy shop . `shapes.toy`/Square#label.
"
    );
}

const PARTS: &[(&str, &[&[&str]])] = &[
    ("toy.project", &[&["package shop\n", "package store\n"]]),
    (
        "app.toy",
        &[
            &["use shapes\n", "use other\n"],
            &["use other\n"],
            &["type Square\n  label : Text\n"],
            &[
                "start() : Circle\n",
                "start() : Square\n",
                "start() : Text\n",
            ],
            &["  do start().grow().label.trim()\n"],
            &["  do Circle\n  do start().size.grow().size\n"],
            &["waste resolve 3000000\n", "waste resolve 1000000\n"],
            &["  do start().grow()\n"],
        ],
    ),
    (
        "shapes.toy",
        &[
            &["use other\n"],
            &["waste answer 900000\n", "waste answer 500000\n"],
            &[
                "type Shape\n",
                "type Shape : Circle\n",
                "type Shape : Loop\n",
            ],
            &[
                "  grow() : Square\n",
                "  grow() : Circle\n",
                "  size : Shape\n",
            ],
            &[
                "type Circle : Shape\n",
                "type Circle : Square\n",
                "type Circle\n",
            ],
            &["  size : Square\n", "  size : Text\n"],
            &["type Square : Shape\n", "type Square : Circle\n"],
            &["  label : Text\n", "  label() : Circle\n"],
            &["type Circle\n  size : Shape\n"],
        ],
    ),
    (
        "other.toy",
        &[
            &[
                "type Circle\n  grow() : Square\n",
                "type Text\n  trim() : Text\n",
            ],
            &["type Loop : Loop\n"],
            &["waste declare 3000000\n"],
            &["waste project 9000000\n"],
            &["waste answer 900000\n", "waste answer 500000\n"],
            &["type Square\n  size : Square\n"],
        ],
    ),
];

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Toy, PARTS, 60);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&Toy, &project());
}

/// The names of all symbols that a file refers to, with a question mark if they are open.
fn links(run: &Run, path: &str) -> String {
    let document = &run.documents[path];
    let references = document.occurrences.iter();
    let references = references.filter(|occurrence| !occurrence.is_definition);
    let names = references.map(|occurrence| {
        let symbol = document.symbols[occurrence.symbol as usize].as_str();
        let is_sign = |sign: char| !sign.is_alphanumeric();
        let name = symbol.trim_end_matches(is_sign).rsplit(is_sign).next();
        let is_open = symbol.starts_with("frigg open ");
        format!(
            "{}{}",
            name.unwrap_or_default(),
            if is_open { "?" } else { "" }
        )
    });
    names.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_spent_budget_leaves_names_open() {
    let code = "  do start().size\n";
    let run_with = |line: &str, in_other: &str| {
        let app = format!("use other\nstart() : Circle\n{code}{line}{code}");
        let other = format!("type Circle\n  size : Circle\n{in_other}");
        let texts = texts(&[("app.toy", &app), ("other.toy", &other)]);
        let run = run(&Toy, &texts, None);
        let definitions = run
            .documents
            .values()
            .flat_map(|document| &document.occurrences);
        let definitions = definitions.filter(|occurrence| occurrence.is_definition);
        (
            links(&run, "app.toy"),
            definitions.count(),
            run.summary.unfinished,
        )
    };
    let expected = |links: &str, definitions: usize, unfinished: usize| {
        (links.to_owned(), definitions, unfinished)
    };
    assert_eq!(
        run_with("", ""),
        expected("toy Circle start size start size", 5, 0)
    );

    let in_file = run_with("waste resolve 3000000\n", "");
    assert_eq!(
        in_file,
        expected("toy Circle start size start? size?", 5, 1)
    );

    // Putting the project together stopped before what the other file declares.
    let in_project = run_with("", "waste project 9000000\n");
    assert_eq!(
        in_project,
        expected("other? Circle? start? size? start? size?", 3, 2)
    );

    // Whatever comes from the other file can be something else then.
    let in_declarations = run_with("", "waste declare 3000000\n");
    assert_eq!(
        in_declarations,
        expected("other? Circle? start size? start size?", 3, 1)
    );

    // Nothing has the name, and the types have each other as base.
    let app = "use other\nstart() : One\n  do start()\n  do start().size\n  do start()\n";
    let other = "type One : Two\ntype Two : One\n";
    let run = run(
        &Toy,
        &texts(&[("app.toy", app), ("other.toy", other)]),
        None,
    );
    assert_eq!(links(&run, "app.toy"), "toy One start start size? start?");
}

#[test]
fn code_that_is_nested_too_deep_stays_open() {
    check::nesting(&Toy, |depth| {
        let (open, close) = ("(".repeat(depth), ").size".repeat(depth));
        let calls = "start(".repeat(depth);
        let app = format!(
            "type Circle\n  size : Circle\nstart() : Circle\nsize() : Circle\n  \
             do {open}start(){close}\n  do {calls}start(){close}\n"
        );
        texts(&[("app.toy", &app)])
    });
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Toy, &project(), 200);
    check::broken_states(&Toy, &project(), 500);
}
