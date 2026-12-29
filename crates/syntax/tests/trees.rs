//! What a caller sees of a tree.
#![allow(clippy::unwrap_used)]

mod json;

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, LazyLock};

use frigg_syntax::{Node, Parser, Point, Query, Tree};
use frigg_syntax_tables::{
    ExternalScanner, ExternalScannerTables, LanguageFn, LanguageTables, Lexer,
};

const SOURCE: &str = "[\n  {\"é\": 1}, // one\n  null]";

fn kinds<'a>(nodes: impl Iterator<Item = Node<'a>>) -> Vec<&'static str> {
    nodes.map(|node| node.kind()).collect()
}

fn find<'a>(tree: &'a Tree, kind: &str) -> Node<'a> {
    let mut nodes = tree.root_node().descendants();
    nodes.find(|node| node.kind() == kind).unwrap()
}

#[test]
fn nodes_know_their_relatives() {
    let tree = json::parse(SOURCE);
    let array = tree.root_node().children().next().unwrap();
    let children: Vec<_> = array.children().collect();
    assert_eq!(
        kinds(array.children()),
        ["[", "object", ",", "comment", "null", "]"]
    );
    assert_eq!(kinds(array.named_children()), ["object", "comment", "null"]);
    assert!(children.iter().all(|child| child.parent() == Some(array)));
    assert!(children[3].is_extra() && children[3].is_named());
    assert_eq!(tree.root_node().parent(), None);
    assert_eq!(kinds(children[1].descendants()).len(), 10);
    assert_eq!(kinds(children[5].descendants()), ["]"]);
}

#[test]
fn fields_name_children_through_hidden_nodes() {
    let tree = json::parse(SOURCE);
    let pair = find(&tree, "pair");
    assert_eq!(pair.child_by_field_name("key").unwrap().kind(), "string");
    // The value is below the hidden `_value`.
    let value = pair.child_by_field_name("value").unwrap();
    assert_eq!(
        (value.kind(), value.field_name()),
        ("number", Some("value"))
    );
    assert_eq!(pair.child_by_field_name("keys"), None);
    assert_eq!(kinds(pair.children_by_field_name("value")), ["number"]);
}

/// The places where [`Node::child_by_field_name`] finds something else than the field names of the
/// children say. A query for nodes without a field agrees with it.
#[test]
fn a_field_leads_to_the_node_of_c() {
    let field = |language: LanguageFn, source: &str, kind: &str, field: &str| {
        let tree = Parser::new(language.into()).parse(source).unwrap();
        let node = find(&tree, kind);
        let found = node.child_by_field_name(field);
        let named = node.children().find(|c| c.field_name() == Some(field));
        let query = Query::new(
            language.into(),
            &format!("({kind} !{field}) @node"),
            Arc::default(),
        )
        .unwrap();
        let mut without = query.captures(&tree, source.as_bytes());
        assert_eq!(without.any(|c| c.node == node), found.is_none(), "{field}");
        [found, named].map(|node| node.map(|node| source[node.byte_range()].to_owned()))
    };
    let some = |text: &str| Some(text.to_owned());
    let lua = frigg_grammar_lua::LANGUAGE;
    // The list of names is a hidden rule with an alias.
    assert_eq!(
        field(lua, "a, b = 1, 2", "assignment_statement", "name"),
        [some("a"), None]
    );
    // The declaration is below a supertype, and the grammar lists no fields for those.
    assert_eq!(
        field(lua, "local a = 1", "chunk", "local_declaration"),
        [None, some("local a = 1")]
    );
    // The members of a class are a hidden rule, which passes on the field for decorators only. A
    // single member takes the place of the rule.
    let typescript = frigg_grammar_typescript::LANGUAGE_TYPESCRIPT;
    assert_eq!(
        field(typescript, "class A { static { z } }", "class_body", "body"),
        [None, None]
    );
    // An error has fields only for a walk.
    let java = frigg_grammar_java::LANGUAGE;
    assert_eq!(
        field(java, "class A { int a( }", "ERROR", "type"),
        [None, None]
    );
}

/// The parser makes a long list from hidden nodes, one in the other. The time must not grow with the
/// square of the length, or this takes minutes.
#[test]
fn long_lists_take_no_longer_per_element() {
    let count = 50_000;
    for (language, start, element, end, kind) in [
        (
            frigg_grammar_roc::LANGUAGE,
            "a = [",
            "1, ",
            "1]\n",
            "list_expr",
        ),
        // The scanner reads up to the arrow to tell these commas from those of the record.
        (
            frigg_grammar_roc::LANGUAGE,
            "x : { a : ",
            "U8, ",
            "U8 -> U8 }\n",
            "function_type",
        ),
        // Here each element has a field.
        (
            frigg_grammar_go::LANGUAGE,
            "package a\nvar ",
            "b, ",
            "b int\n",
            "var_spec",
        ),
    ] {
        let source = format!("{start}{}{end}", element.repeat(count));
        let tree = Parser::new(language.into()).parse(&source).unwrap();
        assert!(!tree.root_node().has_error());
        assert!(find(&tree, kind).children().count() > count);
    }
}

/// Python's scanner needs the indentation after a run of comments before each of them. If it read the
/// rest of the run each time, the parser would give up on this file.
#[test]
fn a_long_run_of_comments_has_a_tree() {
    let count = 40_000;
    let comments = "    # a comment\n  # another\n\n".repeat(count / 2);
    let source = format!("def f():\n    g()\n{comments}    h()\n");
    let python = frigg_grammar_python::LANGUAGE;
    let tree = Parser::new(python.into()).parse(&source).unwrap();
    assert!(!tree.root_node().has_error());
    let nodes = tree.root_node().descendants();
    assert_eq!(nodes.filter(|n| n.kind() == "comment").count(), count);
    let body = find(&tree, "block");
    assert_eq!(body.end_byte(), source.trim_end().len());
}

/// After an error, Lua's scanner looks for the end of a comment at every token. If it read the rest of
/// the file each time, the parser would give up on this file.
#[test]
fn a_long_type_in_lua_has_a_tree() {
    let count = 12_000;
    let source = format!("type A = {{\n{}}}\n", "  a: number,\n".repeat(count));
    let lua = frigg_grammar_lua::LANGUAGE;
    let tree = Parser::new(lua.into()).parse(&source).unwrap();
    assert!(!tree.parser_gave_up());
    let nodes = tree.root_node().descendants();
    let names = nodes.filter(|n| n.kind() == "identifier").count();
    assert_eq!(names, 2 * (count + 1));
}

/// Two versions of the stack read these comments and merge after them, comment by comment. The parser
/// must not use a stack frame for each.
#[test]
fn versions_can_merge_below_many_comments() {
    let count = 50_000;
    let source = format!("*a.B\n\n\tc func(d.E{}", " //\n".repeat(count));
    let tree = Parser::new(frigg_grammar_go::LANGUAGE.into())
        .parse(&source)
        .unwrap();
    let nodes = tree.root_node().descendants();
    assert_eq!(nodes.filter(|n| n.kind() == "comment").count(), count);
}

#[test]
fn positions_count_bytes() {
    let tree = json::parse(SOURCE);
    let value = find(&tree, "number");
    assert_eq!(value.utf8_text(SOURCE.as_bytes()), Ok("1"));
    assert_eq!(value.start_position(), Point::new(1, 9));
    assert_eq!(tree.root_node().end_position(), Point::new(2, 7));
    // The root of a file covers the blank space at its end, but not at its start.
    let tree = json::parse("\n 1 \n");
    assert_eq!(tree.root_node().byte_range(), 2..5);
}

/// The lexer finds an empty pattern after the `/`, and skips the blank space to look for more.
#[test]
fn an_empty_token_does_not_start_after_its_end() {
    let typescript = frigg_grammar_typescript::LANGUAGE_TYPESCRIPT;
    let tree = Parser::new(typescript.into()).parse("/ \n a").unwrap();
    assert_eq!(find(&tree, "regex_pattern").byte_range(), 2..2);
}

#[test]
fn a_parser_forgets_the_last_file() {
    let mut parser = Parser::new(json::language());
    let long = format!("[{}]", "[1, {\"a\": 2}, x], ".repeat(500));
    let first = parser.parse(&long).unwrap();
    let second = parser.parse("[1]").unwrap();
    assert!(first.root_node().has_error() && !second.root_node().has_error());
    assert_eq!(second.root_node().descendants().len(), 5);
    assert_eq!(first.root_node().end_byte(), long.len());
}

/// Frigg uses a parser again after a panic.
#[test]
fn a_parser_forgets_a_file_that_it_did_not_finish() {
    /// Rust's scanner, but it panics at an `X`.
    struct Panics(Box<dyn ExternalScanner>);

    impl ExternalScanner for Panics {
        fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
            assert_ne!(lexer.lookahead(), i32::from(b'X'));
            self.0.scan(lexer, valid_symbols)
        }
        fn serialize(&mut self, buffer: &mut [u8]) -> usize {
            self.0.serialize(buffer)
        }
        fn deserialize(&mut self, buffer: &[u8]) {
            self.0.deserialize(buffer);
        }
    }

    fn scanner() -> &'static ExternalScannerTables {
        let rust = frigg_grammar_rust::LANGUAGE.tables();
        rust.external_scanner.as_ref().unwrap()
    }

    static TABLES: LazyLock<LanguageTables> = LazyLock::new(|| LanguageTables {
        external_scanner: Some(ExternalScannerTables {
            create: || Box::new(Panics((scanner().create)())),
            ..scanner().clone()
        }),
        ..frigg_grammar_rust::LANGUAGE.tables().clone()
    });

    let mut parser = Parser::new(LanguageFn::from_fn(|| &TABLES).into());
    let parse = AssertUnwindSafe(|| parser.parse("fn f() { g(1);X }"));
    assert!(std::panic::catch_unwind(parse).is_err());
    let tree = parser.parse("fn f() {}").unwrap();
    assert_eq!(tree.root_node().byte_range(), 0..9);
    assert!(!tree.root_node().has_error());
}

/// Frigg parses and searches on threads with the usual 2 MiB of stack, also in debug builds. Its
/// queries have at most 4,096 characters.
#[test]
fn deep_nesting_does_not_overflow_the_stack() {
    let nested = |open: &str, count: usize, inner: &str, close: &str| {
        open.repeat(count) + inner + &close.repeat(count)
    };
    let work = move || {
        let source = nested("[", 100_000, "1", "]");
        let tree = json::parse(&source);
        assert_eq!(tree.clone().root_node().descendants().len(), 300_002);
        let tree = json::parse("[1]");
        for (open, close, count) in [("(", ")", 1), ("[", "]", 1), ("(_", ")", 0)] {
            let query = nested(open, 4_080 / (open.len() + 1), "(number)", close) + " @a";
            let query = Query::new(json::language(), &query, Arc::default()).unwrap();
            assert_eq!(query.captures(&tree, b"[1]").count(), count);
        }
    };
    let thread = std::thread::Builder::new().stack_size(2 << 20);
    thread.spawn(work).unwrap().join().unwrap();
}
