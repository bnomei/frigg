//! Matches, captures and messages of queries, as C Tree-sitter 0.26.13 returns them.
#![allow(clippy::unwrap_used)]

mod json;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use frigg_syntax::{Capture, Parser, Query};

/// The matches and the captures of a query, each in its order, or the message
/// for a query that does not compile.
fn run(query: &str, source: &str) -> Result<[String; 2], String> {
    let tree = json::parse(source);
    let query =
        Query::new(json::language(), query, Arc::default()).map_err(|error| error.to_string())?;
    let show = |capture: &Capture<'_>| {
        let name = &query.capture_names()[capture.index];
        format!("{name} {}", &source[capture.node.byte_range()])
    };
    let mut matches = query.matches(&tree, source.as_bytes());
    let mut rows = Vec::new();
    while let Some(captures) = matches.next_match() {
        let row: Vec<_> = captures.map(|capture| show(&capture)).collect();
        rows.push(row.join(", "));
    }
    let captures = query.captures(&tree, source.as_bytes());
    let captures: Vec<_> = captures.map(|capture| show(&capture)).collect();
    Ok([rows.join(" | "), captures.join(" | ")])
}

#[test]
fn matches_are_those_of_c() {
    for (query, source, matches, captures) in [
        // Anchors next to a quantifier that matches nothing.
        (
            "(array (number)* . (string) @s)",
            r#"[1, 2, "a", "b"]"#,
            r#"s "a""#,
            r#"s "a""#,
        ),
        ("(array . (number)* (string) @s)", r#"["a", "b"]"#, "", ""),
        (
            "(array (number) @n (string)? @s .)",
            r#"[1, "a", 2]"#,
            "n 2",
            "n 2",
        ),
        (
            r#"(array "," . (number) @n)"#,
            "[1, 2, 3]",
            "n 2 | n 3",
            "n 2 | n 3",
        ),
        // A repeated branch does not go on with the other branches.
        (
            "(array [(number)+ @n (string) @s] (null) @z)",
            r#"[1, 2, "a", null]"#,
            r#"n 1, z null | n 2, z null | s "a", z null"#,
            r#"n 1 | n 2 | s "a" | z null | z null | z null"#,
        ),
        // Which of several overlapping matches remain, and their order.
        (
            r#"(array (array (number)? @n .)* "]" @e) @o"#,
            "[[1], [2], 3]",
            "o [1], e ] | o [2], e ] | o [[1], [2], 3], n 1, e ] | o [[1], [2], 3], n 2, e ]",
            "o [[1], [2], 3] | o [[1], [2], 3] | o [1] | n 1 | e ] | o [2] | n 2 | e ] | e ] | e ]",
        ),
        (
            "(array (number)? (number) @a (number) @b)",
            "[1, 2, 3]",
            "a 1, b 2 | a 1, b 3 | a 2, b 3",
            "a 1 | a 1 | b 2 | a 2 | b 3 | b 3",
        ),
        (
            "(object (pair key: (string) @k value: (_)? @v .))",
            r#"{"a": 1}"#,
            r#"k "a", v 1"#,
            r#"k "a" | v 1"#,
        ),
        // Predicates compare the text of nodes.
        (
            r#"((string) @s (#match? @s "a"))"#,
            r#"["ab", "b"]"#,
            r#"s "ab""#,
            r#"s "ab""#,
        ),
        (
            r#"((number) @n (#any-of? @n "1" "3")) ((number) @m (#not-eq? @m "1"))"#,
            "[1, 2, 3]",
            "n 1 | m 2 | n 3 | m 3",
            "n 1 | m 2 | n 3 | m 3",
        ),
        (
            "((pair key: (string) @k value: (string) @v) (#eq? @k @v))",
            r#"{"a": "b", "c": "c"}"#,
            r#"k "c", v "c""#,
            r#"k "c" | v "c""#,
        ),
        // An anonymous node as the subtype of a supertype.
        (r#"(_value/"[") @s"#, "[1]", "", ""),
    ] {
        let expected = [matches.to_owned(), captures.to_owned()];
        assert_eq!(run(query, source), Ok(expected), "{query}");
    }
}

/// C takes an error in the place of a child that the grammar renames for a node with that name, and
/// looks inside it for patterns without a fixed root.
#[test]
fn an_error_can_be_in_the_place_of_a_renamed_child() {
    let language = frigg_grammar_typescript::LANGUAGE_TSX.into();
    let query = Query::new(language, "(identifier)? @a", Arc::default()).unwrap();
    // The `*` is an error between the dot and the property.
    let source = "t.*t";
    let tree = Parser::new(language).parse(source).unwrap();
    let mut matches = query.matches(&tree, source.as_bytes());
    let sizes: Vec<_> =
        std::iter::from_fn(|| matches.next_match().map(|captures| captures.len())).collect();
    assert_eq!(sizes, [0, 0, 0, 1, 0, 0, 0, 0]);
}

#[test]
fn messages_are_those_of_c() {
    for (query, message) in [
        ("(numbr) @n", "1:2. Invalid node type \"numbr\""),
        ("(pair keys: (string))", "1:7. Invalid field name \"keys\""),
        (
            "((number) @n (#eq? @m \"1\"))",
            "1:21. Invalid capture name \"m\"",
        ),
        ("(MISS)", "1:2. Invalid node type \"MISS\""),
        (
            "((number) @n .)",
            "1:14. Invalid syntax:\n((number) @n .)\n             ^",
        ),
        (
            "((number) @n (#eq @n 1))",
            "1:18. Invalid syntax:\n((number) @n (#eq @n 1))\n                 ^",
        ),
        ("[]", "1:2. Invalid syntax:\n[]\n ^"),
        (
            "(number) @",
            "1:11. Invalid syntax:\n(number) @\n          ^",
        ),
        (
            "(  number/array)",
            "1:3. Impossible pattern:\n(  number/array)\n  ^",
        ),
        ("(MISSING bad_node)", "1:10. Invalid node type \"bad_node\""),
        (r#"(_value/"bad")"#, "1:9. Invalid node type \"\""),
        (
            "(null)\n((number) @n (#match? @n \"[\"))",
            "2:1. Invalid predicate: Invalid regex '['",
        ),
        (
            "((number) @n (#eq? @n))",
            "1:1. Invalid predicate: Wrong number of arguments to #eq? predicate. Expected 2, got 1.",
        ),
        (
            "(_value /string)",
            "1:9. Invalid syntax:\n(_value /string)\n        ^",
        ),
    ] {
        assert_eq!(run(query, "[]"), Err(format!("Query error at {message}")));
    }
}

/// C 0.26.13 never ends on these, or uses up all memory.
#[test]
fn repeating_what_can_match_nothing_ends() {
    let source = r#"[1, "a", "b", 2]"#;
    for (query, same_as) in [
        // The walk over the first steps of a pattern.
        ("((number)?)+ @n", "(number)* @n"),
        // The steps that can be reached at the end of a parent.
        ("(array [(null) (string)?]+ @s .)", "(array (string)* @s .)"),
        // The analysis of which steps are certain to match.
        (
            "(array ((string)?)+ (number) @n)",
            "(array (string)* (number) @n)",
        ),
        // The states of a running query.
        (
            "(array (((string)?)+ @s (number)) @n)",
            "(array ((string)* @s (number)) @n)",
        ),
    ] {
        assert_eq!(run(query, source), run(same_as, source), "{query}");
    }
}

/// C 0.26.13 counts the depth of a match in 16 bits, and loses matches in deeper nodes.
#[test]
fn matches_can_be_deep() {
    let source = "[".repeat(70_000) + "1" + &"]".repeat(70_000);
    let tree = json::parse(&source);
    // The second pattern also matches nothing, at each of 210,002 nodes.
    for (query, count) in [("(array) @a", 70_000), ("(number)? @a", 210_003)] {
        let query = Query::new(json::language(), query, Arc::default()).unwrap();
        let mut matches = query.matches(&tree, source.as_bytes());
        let found = std::iter::from_fn(|| matches.next_match().map(|_| ())).count();
        assert_eq!(found, count);
    }
}

/// Each of these takes minutes without the flag.
#[test]
fn a_flag_stops_a_query() {
    let stop = Arc::new(AtomicBool::new(false));
    let source = format!("[{}1]", "1, ".repeat(1_000));
    let tree = json::parse(&source);
    let slow = "(array (number)* @a (number)* @b (number)* @c (number)* @d)";
    let slow = Query::new(json::language(), slow, Arc::clone(&stop)).unwrap();
    let work = || {
        let mut matches = slow.matches(&tree, source.as_bytes());
        while matches.next_match().is_some() {}
        assert_eq!(slow.captures(&tree, source.as_bytes()).count(), 0);
        let query = format!("(array {} (null))", "(_)* ".repeat(800));
        Query::new(json::language(), &query, Arc::clone(&stop)).unwrap();
    };
    std::thread::scope(|scope| {
        let search = scope.spawn(work);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!search.is_finished());
        stop.store(true, Ordering::Relaxed);
    });
}

#[test]
fn a_source_without_a_needed_text_cannot_match() {
    for (query, source) in [
        (r#"((string) @s (#eq? @s "\"a\""))"#, r#"["b"]"#),
        (r#"((number) @n (#any-of? @n "7" "8"))"#, "[1]"),
        (r#"((string) @s (#match? @s "^.(ab|cd)"))"#, r#"["ac"]"#),
        (r#"((string) @s (#match? @s "a+(b|cd)?e"))"#, r#"["abc"]"#),
        // Both branches have the capture.
        (r#"([(number) (string)] @v (#eq? @v "7"))"#, r#"["a"]"#),
        (r#"((array (number)+ @n) (#eq? @n "7"))"#, "[1]"),
        // Neither pattern can match.
        (
            r#"((number) @n (#eq? @n "7")) ((null) @z (#eq? @z "nil"))"#,
            "[1, null]",
        ),
        // The second predicate does not help the first.
        (r#"((number) @n (#eq? @n "7") (#not-eq? @n "8"))"#, "[1]"),
    ] {
        assert!(!can_match(query, source), "{query}");
        assert_eq!(run(query, source), Ok(Default::default()), "{query}");
    }
}

#[test]
fn a_source_with_a_match_can_match() {
    for (query, source) in [
        (r#"((number) @n (#any-of? @n "7" "8"))"#, "[8]"),
        (r#"((string) @s (#match? @s "(?i)^.AB"))"#, r#"["ab"]"#),
        (r#"((string) @s (#match? @s "x*b|c"))"#, r#"["b"]"#),
        // A predicate accepts a match without its capture.
        (
            r#"((array (number)? @n (string) @s) (#eq? @n "7"))"#,
            r#"["a"]"#,
        ),
        (r#"([(number) @n (string) @s] (#eq? @n "7"))"#, r#"["a"]"#),
        (r#"((array (number)* @n) @a (#any-of? @n "7"))"#, r#"["a"]"#),
        // The other pattern matches.
        (r#"((number) @n (#eq? @n "7")) (null) @z"#, "[1, null]"),
        // These refuse no node because a text is missing.
        (r#"((number) @n (#not-eq? @n "7"))"#, "[1]"),
        (r#"((number) @n (#not-match? @n "7"))"#, "[1]"),
        (r#"((number) @n (#any-eq? @n "7"))"#, "[1]"),
        (
            r#"((array (number) @a (number) @b) (#eq? @a @b))"#,
            "[1, 1]",
        ),
    ] {
        assert!(can_match(query, source), "{query}");
        assert_ne!(run(query, source), Ok(Default::default()), "{query}");
    }
}

fn can_match(query: &str, source: &str) -> bool {
    let query = Query::new(json::language(), query, Arc::default()).unwrap();
    query.can_match(source.as_bytes())
}
