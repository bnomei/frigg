//! Tests the crate with a small language, which is an example to start from.

#[path = "toy/language.rs"]
mod language;

use std::sync::atomic::{AtomicUsize, Ordering};

use frigg_scip::check::{self, Run, Texts, run};
use frigg_scip::{File, update};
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
3:27-31 -> frigg outside toy . trim.
3:34-38 -> frigg outside toy . trim.
4:6-13 -> frigg outside toy . missing.
"
    );
}

#[test]
fn a_name_with_another_meaning_is_not_from_outside() {
    let texts = texts(&[(
        "a.toy",
        "make() : Text\n  do make(:make)\n  do make(:gone)\nMake() : Text\n  do Make(:Make)\n",
    )]);
    let run = run(&Toy, &texts, None);
    let text = document(&run, "a.toy");
    let lines = text.lines().skip(3).collect::<Vec<_>>();
    let expected = [
        "2:6-10 -> frigg toy . . `a.toy`/make().",
        "2:12-16 -> frigg toy . . `a.toy`/make().",
        "3:6-10 -> frigg toy . . `a.toy`/make().",
        "3:12-16 -> frigg outside toy . gone.",
        "4:1-5 = frigg toy . . `a.toy`/Make(). Function of frigg toy . . `std.toy`/Text#",
        "4:10-14 -> frigg outside toy . Text.",
        "5:6-10 -> frigg toy . . `a.toy`/Make().",
        "5:12-16 -> frigg toy . . `a.toy`/Make().",
        // Frigg lists all uses of something in a known package, so this one stays.
        "5:12-16 -> frigg outside toy . kit/Make.",
    ];
    assert_eq!(lines, expected);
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
    (
        "home.page",
        &[
            &["Circle grow \n", "Text gr-ow \n"],
            &["Loop missing \n", "si-ze trim \n"],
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

/// A page can use what the project declares, and declares nothing itself.
#[test]
fn files_in_another_language_leave_the_names_of_the_project_open() {
    let mut texts = project();
    let without = run(&Toy, &texts, None);
    let page = "Circle gr-ow Text\nCircle missing\n";
    texts.insert("home.page".to_owned(), page.to_owned());
    let run_all = run(&Toy, &texts, Some(&without));
    assert_eq!(
        document(&run_all, "home.page"),
        "\
1:1-7 -> frigg open toy . Circle.
1:8-13 -> frigg open toy . grow.
2:1-7 -> frigg open toy . Circle.
"
    );
    assert_eq!(run_all.documents["home.page"].declarations, []);
    assert_eq!((run_all.summary.files, run_all.summary.read), (3, 1));
    assert_eq!(run_all.summary.resolved, 1);
    for (path, document) in &without.documents {
        assert_eq!(run_all.documents[path], *document);
    }
    // Only a name that it has matters to a page. The other two files are the one with the edit, and
    // one that uses the module.
    let edited = |line: &str| {
        let mut texts = texts.clone();
        if let Some(text) = texts.get_mut("shapes.toy") {
            text.push_str(line);
        }
        run(&Toy, &texts, Some(&run_all))
    };
    assert_eq!(edited("type Other\n").summary.resolved, 2);
    let next = edited("type missing\n");
    assert_eq!(next.summary.resolved, 3);
    assert_eq!(links(&next, "home.page"), "Circle? grow? Circle? missing?");

    check::moves(&Toy, &texts);
    check::unreadable_files(&Toy, &texts, &[]);
    check::broken_states(&Toy, &texts, 200);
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

    // Then a page could mean anything with each of its words.
    let page = |other: &str, page: &str| {
        let texts = texts(&[("home.page", page), ("other.toy", other)]);
        let run = run(&Toy, &texts, None);
        (links(&run, "home.page"), run.summary.unfinished)
    };
    let known = page("type Circle\n", "Circle missing");
    assert_eq!(known, ("Circle?".to_owned(), 0));
    let unknown = page("waste project 9000000\ntype Circle\n", "Circle missing");
    assert_eq!(unknown, ("Circle? missing?".to_owned(), 2));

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

/// Thousands of small files could each do a lot. Those that come first can, and the others only have
/// what every file can take. That does not depend on what an earlier run knew.
#[test]
fn files_share_what_they_take_beyond_their_text() {
    let project = |heavy: std::ops::Range<usize>| {
        let mut texts = texts(&[("other.toy", "type Circle\n  size : Circle\n")]);
        for number in 0..200 {
            let waste = match heavy.contains(&number) {
                true => "waste resolve 1900000\n",
                false => "",
            };
            let text = format!("use other\nstart() : Circle\n{waste}  do start().size\n");
            texts.insert(format!("app{number:03}.toy"), text);
        }
        texts
    };
    let is_linked = |run: &Run, number: usize| {
        let links = links(run, &format!("app{number:03}.toy"));
        assert!(["toy Circle start size", "toy Circle start? size?"].contains(&&links[..]));
        !links.contains('?')
    };
    let all = run(&Toy, &project(0..200), None);
    let count = (0..200)
        .take_while(|number| is_linked(&all, *number))
        .count();
    assert!((100..110).contains(&count), "{count}");
    assert!((count..200).all(|number| !is_linked(&all, number)));
    assert_eq!(all.summary.unfinished, 200 - count);

    let mut last = all;
    for heavy in [50..200, 0..150, 0..20, 0..200, 100..200] {
        let texts = project(heavy.clone());
        let fresh = run(&Toy, &texts, None);
        let next = run(&Toy, &texts, Some(&last));
        assert!(next.documents == fresh.documents, "{heavy:?}");
        assert!(next.state == fresh.state, "{heavy:?}");
        // The others need no more than every file can take.
        assert!((0..200).all(|number| heavy.contains(&number) || is_linked(&next, number)));
        last = next;
    }
}

/// A run in which `read` says what is in a file. The signatures say that nothing ever changes.
fn run_reading(
    texts: &Texts,
    earlier: Option<&Run>,
    read: impl Fn(&str) -> Option<String> + Sync,
) -> Run {
    let files = texts.iter().map(|(path, text)| File {
        path: path.clone(),
        bytes: text.len() as u64,
        signature: 1,
    });
    let mut run = Run::default();
    let updated = update(
        &Toy,
        1,
        &files.collect::<Vec<_>>(),
        read,
        earlier.map(|earlier| earlier.state.as_slice()),
        |document| document,
        |path, document| {
            let document = document.map(|document| (path.to_owned(), document));
            run.documents.extend(document);
            Ok(())
        },
    );
    (run.state, run.summary) = updated.expect("nothing here can fail");
    run
}

/// Two files declare the name, and it means what is in the last one.
#[test]
fn a_file_that_cannot_be_read_hides_no_name_that_it_could_declare() {
    let texts = texts(&[
        ("app.toy", "use shapes\nstart() : Circle\n"),
        ("one/shapes.toy", "type Circle\n"),
        ("toy.project", "package shop\n"),
        ("two/shapes.toy", "type Circle\n"),
    ]);
    let run_without = |unreadable: &str, earlier: Option<&Run>| {
        let read = |path: &str| texts.get(path).filter(|_| path != unreadable).cloned();
        run_reading(&texts, earlier, read)
    };
    let first = run_without("two/shapes.toy", None);
    assert_eq!(links(&first, "app.toy"), "shapes? Circle?");
    let without_manifest = run_without("toy.project", None);
    for earlier in [&first, &without_manifest] {
        assert_eq!((earlier.summary.read, earlier.summary.unfinished), (3, 1));

        // Only the signature says that nothing changed.
        let next = run_without("", Some(earlier));
        assert_eq!((next.summary.read, next.summary.unfinished), (1, 0));
        let app = document(&next, "app.toy");
        assert!(
            app.contains("-> frigg toy shop . `two/shapes.toy`/Circle#"),
            "{app}"
        );
    }
}

/// The state has no record of a file that nobody could read, or that changed after its declarations
/// were read. Names in other files depend on it all the same.
#[test]
fn a_file_without_a_record_is_missed_when_it_is_deleted() {
    let texts = texts(&[
        ("app.toy", "use shapes\nstart() : Circle\n"),
        ("shapes.toy", "type Circle\n"),
        ("work.toy", "stop()\n"),
    ]);
    let is_deleted = |path: &str| path == "shapes.toy";
    let unreadable = run_reading(&texts, None, |path| {
        texts.get(path).filter(|_| !is_deleted(path)).cloned()
    });
    assert_eq!(links(&unreadable, "app.toy"), "shapes? Circle?");
    let reads = AtomicUsize::new(0);
    let changed = run_reading(&texts, None, |path| {
        let is_later = is_deleted(path) && reads.fetch_add(1, Ordering::Relaxed) > 0;
        let text = texts.get(path)?;
        Some(format!("{text}{}", if is_later { "stop()\n" } else { "" }))
    });
    assert_eq!(links(&changed, "app.toy"), "toy Circle");

    let mut texts = texts;
    texts.retain(|path, _| !is_deleted(path));
    for work in ["stop()\n", "\nstop()\n"] {
        texts.insert("work.toy".to_owned(), work.to_owned());
        let fresh = run(&Toy, &texts, None);
        for earlier in [&unreadable, &changed] {
            let next = run(&Toy, &texts, Some(earlier));
            assert!(!next.summary.is_unchanged);
            assert_eq!(document(&next, "app.toy"), document(&fresh, "app.toy"));
            assert!(next.documents == fresh.documents && next.state == fresh.state);
        }
    }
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
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&Toy, &project(), &[]);
    // Of two modules with the same name the last one counts. Without it, the first one does.
    let twins = texts(&[
        ("app.toy", "use shapes\nstart() : Circle\n"),
        ("shapes.toy", "type Circle\n"),
        ("two/shapes.toy", "type Square\n"),
        ("work.toy", "stop()\n"),
    ]);
    check::unreadable_files(&Toy, &twins, &[]);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Toy, &project(), 200);
    check::broken_states(&Toy, &project(), 500);
}
