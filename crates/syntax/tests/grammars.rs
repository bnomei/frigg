//! Runtime compatibility and language-specific regressions for the workspace grammars.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use frigg_syntax::{KindTable, Language, Parser, Query};
use frigg_syntax_tables::LanguageFn;

/// Each grammar with a file, and the kind of its first named node.
const GRAMMARS: [(LanguageFn, &str, &str); 14] = [
    (
        frigg_grammar_blood::LANGUAGE,
        "const A: u32 = 1u32\n",
        "const_item",
    ),
    (frigg_grammar_go::LANGUAGE, "package a\n", "package_clause"),
    (
        frigg_grammar_goose::LANGUAGE,
        "fn a() { return b from a; /* /* */ */ }\n",
        "function_declaration",
    ),
    (
        frigg_grammar_java::LANGUAGE,
        "class A {}\n",
        "class_declaration",
    ),
    (
        frigg_grammar_kotlin::LANGUAGE,
        "class A {}\n",
        "class_declaration",
    ),
    (
        frigg_grammar_lua::LANGUAGE,
        "local a = [[b]]\n",
        "variable_declaration",
    ),
    (frigg_grammar_nim::LANGUAGE, "let a = 1\n", "let_section"),
    (frigg_grammar_php::LANGUAGE, "<?php echo 1;\n", "php_tag"),
    (
        frigg_grammar_python::LANGUAGE,
        "def a():\n  pass\n",
        "function_definition",
    ),
    (
        frigg_grammar_rattle::LANGUAGE,
        "fn a(n: u8) -> u8 requires { n < 8 } ensures { result ≡ n } { n }",
        "function_item",
    ),
    (frigg_grammar_roc::LANGUAGE, "a = 1\n", "value_declaration"),
    (
        frigg_grammar_rust::LANGUAGE,
        "fn a() { r#\"b\"#; }\n",
        "function_item",
    ),
    (
        frigg_grammar_typescript::LANGUAGE_TSX,
        "let a = <b>c</b>;\n",
        "lexical_declaration",
    ),
    (
        frigg_grammar_typescript::LANGUAGE_TYPESCRIPT,
        "let a: b;\n",
        "lexical_declaration",
    ),
];

#[test]
fn tables_are_consistent() {
    for (language, ..) in GRAMMARS {
        let tables = language.tables();
        assert_eq!(tables.validate(), Ok(()), "{tables:?}");
    }
}

#[test]
fn files_parse_without_errors() {
    for (language, source, kind) in GRAMMARS {
        let language = Language::from(language);
        let tree = Parser::new(language).parse(source).unwrap();
        let root = tree.root_node();
        assert!(!root.has_error(), "{language:?}: {source}");
        assert_eq!(root.named_children().next().unwrap().kind(), kind);
        let query = Query::new(language, &format!("({kind}) @a"), Arc::default()).unwrap();
        assert_eq!(query.captures(&tree, source.as_bytes()).count(), 1);
    }
}

#[test]
fn rattle_keeps_embedded_proofs_out_of_executable_syntax() {
    let language = frigg_grammar_rattle::LANGUAGE.into();
    let mut parser = Parser::new(language);
    let source = r#"
ghost { from proof.A use valid };
pub struct Slot<T> { pin data: T, pub ghost ready: { valid data } }
trait Read { ghost value: { Self → ℕ }; final fn check(&self) ensures { value self.now ≡ 1 } { } }
impl Read for Slot<u8> as ReadByte { ghost value = { λ it. it.data }; }
fn run<level l>(slot: &pin mut Slot<u8>) logic l
    ghost start: { ℕ }
    requires* owns { record { field = "}"; {- {- } -} -} f(slot) } }
    ensures answer { result ≡ 1 -- } and fake()
    }
{
    prove! { g(slot) };
    let f = |x: u8| -> u8 requires { x < 8 } { real(x) };
    f(1);
}
"#;
    let tree = parser.parse(source).unwrap();
    assert!(!tree.root_node().has_error());
    let query = Query::new(language, "(function_item (contract_clause \"ensures\" name: (identifier) @label body: (proof_block)))", Arc::default()).unwrap();
    assert_eq!(query.captures(&tree, source.as_bytes()).count(), 1);
    let calls: Vec<_> = tree
        .root_node()
        .descendants()
        .filter(|n| n.kind() == "call_expression")
        .map(|n| &source[n.byte_range()])
        .collect();
    assert_eq!(calls, ["real(x)", "f(1)"]);
    let broken = parser.parse("fn run() ensures { f() { ").unwrap();
    assert!(broken.root_node().has_error());
    assert!(
        !broken
            .root_node()
            .descendants()
            .any(|n| n.kind() == "call_expression")
    );
}

#[test]
fn lua_recovery_keeps_calls_between_long_strings() {
    let mut parser = Parser::new(frigg_grammar_lua::LANGUAGE.into());
    for prefix in ["", ") ", "'unfinished\nlocal t = "] {
        let source =
            format!("local s = {prefix}[=[one ]] hidden()]=]\napi.run()\nlocal u = [[two()]]");
        let tree = parser.parse(&source).unwrap();
        let root = tree.root_node();
        assert_eq!(root.has_error(), !prefix.is_empty(), "{source}");
        let strings: Vec<_> = root
            .descendants()
            .filter(|node| node.kind() == "string_content")
            .map(|node| &source[node.byte_range()])
            .collect();
        assert!(strings.ends_with(&["one ]] hidden()", "two()"]), "{source}");
        let calls: Vec<_> = root
            .named_children()
            .filter(|node| node.kind() == "function_call")
            .map(|node| &source[node.byte_range()])
            .collect();
        assert_eq!(calls, ["api.run()"], "{source}");
    }
}

#[test]
fn lua_long_comments_only_start_in_code() {
    let source =
        "local a = '--[['\nlocal b = \"\\z\n--[=[\"\n-- --[[\n--[=[ ]]\nhidden()\n]=]\napi.run()";
    let tree = Parser::new(frigg_grammar_lua::LANGUAGE.into())
        .parse(source)
        .unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    let comments: Vec<_> = root
        .descendants()
        .filter(|node| node.kind() == "comment")
        .map(|node| &source[node.byte_range()])
        .collect();
    assert_eq!(comments, ["-- --[[", "--[=[ ]]\nhidden()\n]=]"]);
}

/// PHP ends a heredoc or nowdoc at the first line that starts with its word, unless a longer name
/// starts with it.
#[test]
fn php_heredocs_end_where_php_ends_them() {
    let heredocs = [
        ("<<<'YAML'\na: 1\nYAML", ["]", " ]", ", 2]", " => 1]"]),
        ("<<<YAML\n  a: $b\n  YAML", ["]", " ]", "\n]", "\n, 2]"]),
        ("<<<A\nA", [".'b']", " . 'b']", "[0]]", "/* c */]"]),
        ("<<<'A'\r\n\r\n\tx\r\n\tA", ["]", "?? 1]", "\t]", "// c\n]"]),
        // The word inside a line, or as the start of a longer name.
        (
            "<<<A\nA1 Aé\nx A;\n$b A]\n{$b} A)\n\\n A\n$b[0] A.\nA",
            ["]", ", 2]", " ]", "->b]"],
        ),
        (
            "<<<'A'\nA1 Aé\nx A;\n$b A]\n\u{c}A\n.A\nA",
            ["]", " ]", ", 2]", "\n]"],
        ),
    ];
    let mut parser = Parser::new(frigg_grammar_php::LANGUAGE.into());
    for (heredoc, rests) in heredocs {
        for rest in rests {
            let source = format!("<?php\nf(['a', {heredoc}{rest}); $c = 1;\n");
            let tree = parser.parse(&source).unwrap();
            assert!(!tree.root_node().has_error(), "{source}");
            let found: Vec<_> = (tree.root_node().descendants())
                .filter(|node| matches!(node.kind(), "heredoc" | "nowdoc"))
                .map(|node| &source[node.byte_range()])
                .collect();
            assert_eq!(found, [heredoc], "{source}");
        }
    }
    let nested = "<?php\n$a = <<<A\n{$b[<<<B\nc\nB]}\nA; $c = 1;\n";
    let tree = parser.parse(nested).unwrap();
    assert!(!tree.root_node().has_error(), "{nested}");
}

/// PHP 8.6 compiles each of these.
#[test]
fn php_that_php_accepts_parses_without_errors() {
    let sources = [
        // Keywords as names.
        "f(list: 1, new: 2, null: 3, true: 4, static: 5, enum: 6, print: 7, yield: 8, if: 9);",
        "class A { function &print() {} function &list() {} const int LIST = 1, class_ = 2; }",
        "class A { const string|int PRINT = 1, NULL = 2, Enum = 3; const null = 4, true = 5; }",
        "function readonly(Enum $a): Enum { return readonly(Enum::from(Enum)); } class Enum {}",
        "use Enum\\A; use List\\B\\{C, D,}; use \\Match\\{E}; $a = new Fn\\F; Enum\\f();",
        "Enum: self: null: goto Enum;",
        // Traits.
        "class A { use B, C, D { B::f insteadof C, \\D; f as private; g as list; h as final; } }",
        "class A { use B { list as protected; self as public default; B::print as fn; } }",
        // Parameters, arguments and declarations.
        "class A { function __construct(public private(set) int $a, final $b, readonly C $d) {} }",
        "$f = f(?, 1, ...); $g = f(a: ?); $h = f(...,);",
        "declare(strict_types=1, TICKS=1);",
        "switch ($a) { ; case 1: } switch ($a): ; default: endswitch;",
        "$a = match ($b) { 1, 2 => 3, default, => 4 };",
        // Operands.
        "$a = (int) match ($b) { 1 => 2 }; $c = (array) include 'd'; $e = !match ($f) {};",
        "$a = clone $b = clone $c ??= new D; $e = clone($f, ['g' => 1]); $h = clone(object: $i);",
        "(void) f(); exit(status: 1); $a = die(...);",
        "null->a; true['a']; false?->b(); NULL::class;",
        "function f() { yield\n  from g(); $a = (bool) yield 1; }",
        // Strings and numbers.
        "$a = b<<<A\n# b\n// c\n/* d\n\n#e $f\nA . B<<<'G'\n# h\nG;",
        "\"$a[list] $a->class\"; $b = 1_0.5_0e1_0 . .5 . 6.;",
        "f(); __halt_compiler(); {{{ \"a <?php '",
    ];
    let mut parser = Parser::new(frigg_grammar_php::LANGUAGE.into());
    for source in sources {
        let source = format!("<?php\n{source}\n");
        let tree = parser.parse(&source).unwrap();
        assert!(!tree.root_node().has_error(), "{source}");
    }
}

#[test]
fn a_kind_table_finds_every_kind_with_a_name() {
    // The keyword `module` and the declaration have the same name, but not the same number.
    let source = "module a { b( }\ndeclare module \"c\" {}\n";
    for language in [
        frigg_grammar_typescript::LANGUAGE_TYPESCRIPT,
        frigg_grammar_typescript::LANGUAGE_TSX,
    ] {
        let tree = Parser::new(language.into()).parse(source).unwrap();
        let entry_for = |kind: &str| matches!(kind, "module" | "ERROR").then(|| kind.len());
        let table = KindTable::new(language.into(), entry_for);
        let mut found = Vec::new();
        for node in tree.root_node().descendants() {
            assert_eq!(table.get(node), entry_for(node.kind()), "{node:?}");
            if table.get(node).is_some() {
                found.push((node.kind(), node.is_named()));
            }
        }
        found.sort_unstable();
        found.dedup();
        assert_eq!(
            found,
            [("ERROR", true), ("module", false), ("module", true)]
        );
    }
}

/// Roc 0.1.0 compiles code like this.
#[test]
fn roc_that_roc_accepts_parses_without_errors() {
    let sources = [
        "app [main!] { pf: platform \"../platform/main.roc\" }\n",
        "import src/Glue\nimport src/parts/Glue.Part as Part exposing [part]\n",
        "platform \"\"\n    requires {} { init! : () => U64, step! : U64, U64 => U64 }\n    \
         exposes []\n    packages {}\n    provides { \"step\": step! }\n",
        // Types.
        "a.Showable : where [a.to_str : a -> Str]\nshow : a -> Str where [a.Showable]\n",
        "a.Parseable(e) :\n    where [\n        a.parse : Str -> Try(a, e),\n    ]\n",
        "f = |x| {\n    Local := [L(U64)].{\n        get = |Local.L(n)| n\n    }\n    Id : U64\n    x\n}\n",
        "f = || {\n    var $n : U64\n    $n = 1\n    $n\n}\n",
        // Strings.
        "a = \"costs \\$5\"\nb = \"$${name} $ $5 ${name}$\"\n",
        "a = \"5\".Money.Cents\nb = 1.5.Money.Cents.name()\nc = 1.U8\n",
        // Values and patterns.
        "a = (1,)\nb = (-1 + a)\nc = (-1, a)\nd = (|| 1)()\n",
        "{ a } = b\n{ c: { d } } = f(b)?\ng = |{ h } as i| i\n",
        "f = |x|\n    { config: { a, b }, c } = read(x)\n    name = show(a, c)\n    (name, b)\n",
        "a = match b {\n    [\"-v\" as flag, .. as rest] => f(flag, rest)\n    _ => 1\n}\n",
    ];
    let mut parser = Parser::new(frigg_grammar_roc::LANGUAGE.into());
    for source in sources {
        let tree = parser.parse(source).unwrap();
        assert!(!tree.root_node().has_error(), "{source}");
    }
}

#[test]
fn roc_distinguishes_an_export_named_match_from_a_match_expression() {
    let mut parser = Parser::new(frigg_grammar_roc::LANGUAGE.into());
    let source = "interface Ranges exposes [match] imports []\n\
                  match = { start: At 0, end: Before 8 }\n\
                  read = |x| match x { On => 1, Off => 0 }\n";
    let tree = parser.parse(source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    let identifiers = root
        .descendants()
        .filter(|node| node.kind() == "identifier" && &source[node.byte_range()] == "match");
    assert_eq!(identifiers.count(), 2);
    assert!(root.descendants().any(|node| node.kind() == "match_expr"));
}

/// Distinguish `for!` and `expect!` from calls, and pattern captures from interpolation.
#[test]
fn roc_reads_effectful_loops_and_tests_and_names_in_string_patterns() {
    let source = "f! = |lines, path| {\n    for! line in lines {\n        g!(line)\n    }\n    \
                  match path {\n        \"notes/${name}.txt\" => \"${name}\"\n        \
                  _ => \"\"\n    }\n}\nexpect! f!([], \"\") == \"\"\n";
    let mut parser = Parser::new(frigg_grammar_roc::LANGUAGE.into());
    let tree = parser.parse(source).unwrap();
    let nodes = tree.root_node().descendants();
    let kinds: Vec<_> = nodes.map(|node| node.kind()).collect();
    for kind in [
        "for_expr",
        "expect",
        "string_pattern_capture",
        "interpolation_char",
    ] {
        let count = kinds.iter().filter(|found| **found == kind).count();
        assert_eq!(count, 1, "{kind}");
    }
}

/// rustc accepts each of these, some only on nightly.
#[test]
fn rust_that_rustc_accepts_parses_without_errors() {
    let sources = [
        // Attributes and macros.
        "fn f() { (1, #[cfg(x)] 2, #[a] #[b] 3); let S { #[cfg(x)] a, .. } = d; g(|#[a] b| b, |c,| c); }",
        "fn f() -> u8 { bool!(a); u8! { b } + 1 }",
        "macro_rules! t { [$] => { $crate::A }; [~] => { $crate::B }; ($a:ident, $) => { 1 }; }",
        "pub macro m($a:expr, $($b:tt)*) { $a } macro n { ($a:ty) => { a }, () => { b } }",
        // `safe` is a name nearly everywhere.
        "unsafe extern \"C\" { safe fn f(); pub safe static A: u8; pub unsafe static mut B: u8; }",
        "mod safe; fn safe(safe: bool) { if safe { safe::<u8>() } match a { safe @ 1 => S { safe }, safe => 3 } }",
        // Types, patterns and bounds.
        "type A = Box<dyn 'a + Send>; type B = A<-1>; type C = d::<E::<F>>; fn f() -> impl 'a + Send {}",
        "fn f<T>(&_: &u8) where T:, 'a:, u8: 'a + B { let a: &_ = b; let c = d as fn(&_) -> _; g(|&_| 1); }",
        "fn f() { let S { 0: a, 1: ref b } = c; let A::<B> { c } = d; } trait A: {} struct B<T:>(T);",
        "struct A where B: C; pub impl T for u8 {} pub unsafe extern \"C\" { fn f(); }",
        // Nightly.
        "struct S { a: u8 = 1, pub b: Option<u8> = None } fn f() { S { .. }; S { a, .. }; }",
        "pub const unsafe trait T: [const] A + [const] B<C = u8> {} const impl<A: [const] B> T for A {}",
        "impl const T for u8 {} const fn f<A: ~const B + const C>(a: impl [const] D, b: &dyn [const] E) {}",
        "pub impl(crate) trait T {} impl(in a::b) unsafe trait U {} impl (A, B) {}",
    ];
    let mut parser = Parser::new(frigg_grammar_rust::LANGUAGE.into());
    for source in sources {
        let tree = parser.parse(source).unwrap();
        assert!(!tree.root_node().has_error(), "{source}");
    }
}

/// Kotlin 2.2 compiles code like this.
#[test]
fn kotlin_that_kotlin_accepts_parses_without_errors() {
    let sources = [
        // Statements end at a line break, unless the next line goes on.
        "fun f() {\n    a.b()\n    (c as D).e()\n    val x = 1\n    ::g.h()\n    -i\n}\n",
        "fun f() {\n    a()\n    // c\n    /* /* d */ */\n        .b()\n        ?: return\n    c()\n}\n",
        "fun f() {\n    a()\n    @B(\"//\") { it }\n    c()\n    @D val e = 1\n    g()\n    label@ { h() }\n}\n",
        "fun f() {\n    if (a) b\n    // c\n    else d\n    try { } // e\n    catch (g: H) { }\n    val catch = i\n}\n",
        "fun <T> f(): T\n    // c\n    where T : A, T : B<T> = where(c)\n",
        "fun f() { if (a) b; else c }\nval d = if (e) f; else g\nval h = when { i -> if (j) k; else -> l }\n",
        "val a = b { c\n    -> [c] }\n",
        // Class headers.
        "class A // b\n    @Inject\n    internal constructor(val c: Int) : D(c), E by f {\n    init { }\n}\n",
        "class A\n@B(\"(\") class C\nprivate class D\n",
        "class A(b: B) : C by b\n{\n    val d = 1\n}\n",
        "class A { companion { fun b() { } } }\ncompanion fun A.c() { }\n",
        // Properties.
        "val a: List<Int>\n    field = mutableListOf()\nfun f() {\n    var field = 0\n    field = 2\n}\n",
        "val String.a: Int by lazy { 1 }\nval b\n    get() = 1\n    private set\n",
        // Strings.
        "val a = \"$this \\$\\\"b\"\nval c = \"\"\"\\$\"\"\"\n",
        "val a = $$\"$b $${c} $\"\nval d = \"\"\"\\\"\"\"\nval e = \"\\$ ${f(\"${g}\")} $h\"\n",
        // Expressions and types.
        "val a = when (val b = c) { is D if e -> 1; else if f -> 2; else -> null }\n",
        "val a = String?::plus\nval b = c<D>::e\nval g: suspend A.(B) -> C? = { (h, i), _ -> h }\n",
        "context(a: A) fun `b c`(vararg d: Int = 1u) = 0x1L until 1e3f\n",
    ];
    let mut parser = Parser::new(frigg_grammar_kotlin::LANGUAGE.into());
    for source in sources {
        let tree = parser.parse(source).unwrap();
        assert!(!tree.root_node().has_error(), "{source}");
    }
}

/// Each of these also reads as calls and infix functions, with a keyword or `companion` as a name.
#[test]
fn kotlin_declarations_are_not_read_as_calls() {
    let sources = [
        (
            "@A\ninternal val B.c\n    get() = 1\n",
            "property_declaration",
        ),
        (
            "public sealed interface A {\n    public companion object {\n        @B\n        internal fun c() = 1\n    }\n}\n",
            "companion_object",
        ),
        (
            "class A {\n    class B : C by d() {\n        fun e() { }\n    }\n    companion object { }\n}\n",
            "companion_object",
        ),
        (
            "val a = b(object : C(), D { override fun e() = 1 })\n",
            "class_body",
        ),
    ];
    let mut parser = Parser::new(frigg_grammar_kotlin::LANGUAGE.into());
    for (source, kind) in sources {
        let tree = parser.parse(source).unwrap();
        let root = tree.root_node();
        assert!(!root.has_error(), "{source}");
        assert!(
            root.descendants().any(|node| node.kind() == kind),
            "{source}"
        );
        assert!(
            root.descendants()
                .all(|node| node.kind() != "lambda_literal"),
            "{source}"
        );
    }
}

/// A quote or a comment without an end, as in a file that is being edited, ends with its line.
#[test]
fn kotlin_finds_declarations_after_an_open_quote_or_comment() {
    let sources = [
        "val a = \"b\nfun c() = 1\nclass D { fun e() { f(\"g\") } }\n",
        "@A(\"b)\nclass D { fun c() { f(\"g\") }\n    fun e() { } }\n",
        "/* a\nfun c() = 1\nclass D { fun e() { } }\n",
        "/* a /* b */\nfun c() = 1\nclass D { fun e() { } }\n",
    ];
    let mut parser = Parser::new(frigg_grammar_kotlin::LANGUAGE.into());
    for source in sources {
        let tree = parser.parse(source).unwrap();
        let count = |kind| {
            let nodes = tree.root_node().descendants();
            nodes.filter(|node| node.kind() == kind).count()
        };
        assert_eq!(count("function_declaration"), 2, "{source}");
        assert_eq!(count("class_declaration"), 1, "{source}");
    }
}

/// Blood 0.0.25 accepts these forms, but the upstream grammar rejects or misparses them.
#[test]
fn blood_that_upstream_does_not_read() {
    for (source, kind, expected) in [
        (
            "fn f(a: A) { match a { .X => sql\"SELECT 1\", .Y => c.d\"\"\"e\"\"\"? } }",
            "tagged_string",
            &["sql\"SELECT 1\"", "c.d\"\"\"e\"\"\""][..],
        ),
        (
            "fn f() { html\"<d>${html\"<e></e>\"}</d>\" }",
            "tagged_string",
            &["html\"<d>${html\"<e></e>\"}</d>\"", "html\"<e></e>\""],
        ),
        // These are two statements.
        ("fn f() { html\n\"<e></e>\" }", "tagged_string", &[]),
        (
            "fn f() { let g = { f()? } catch { e => 1 } }",
            "catch_expr",
            &["{ f()? } catch { e => 1 }"],
        ),
        (
            "fn f() { a ?? b || c()? catch { e => 1 } }",
            "catch_expr",
            &["b || c()? catch { e => 1 }"],
        ),
        (
            "test \"a ${...} $b ${\"c\"} ${ {\" { \"$d ${e}\" }",
            "identifier",
            &["e"],
        ),
        (
            "prop \"$a ${...}\" (b: u8) where b > 1 { \"$c\" }",
            "interpolation_name",
            &["$c"],
        ),
        (
            "fn f() { if a is B { c } && d(c) { return 1 } }",
            "if_expr",
            &["if a is B { c } && d(c) { return 1 }"],
        ),
        (
            "fn f() { if a is B { c, .. } && d == e { return g } }",
            "if_expr",
            &["if a is B { c, .. } && d == e { return g }"],
        ),
        (
            "fn f() { if a > b { return false }\n{ c() } }",
            "if_expr",
            &["if a > b { return false }"],
        ),
        (
            "fn f() { let a: B = B { c }\nlet d = B\n{ c } }",
            "construct_expr",
            &["B { c }"],
        ),
        (
            "fn f() { let a = b() ?? return\ndefer c(a) }",
            "defer_statement",
            &["defer c(a)"],
        ),
        (
            "fn f() { while a { let b = c() ?? break // d\nif b { return\n} }\nreturn A {\nd: 1 } }",
            "break_expr",
            &["break"],
        ),
        (
            "fn f() { let b = c() ?? return\nif b { d() }\nreturn A {\nd: 1 } }",
            "return_expr",
            &["return", "return A {\nd: 1 }"],
        ),
        (
            "fn f() { let a = b\n- c\nif a { return 1 }\n-1 }",
            "unary_expr",
            &["-1"],
        ),
        (
            "fn f(assert: bool) { if assert { assert a }\nassert | b }",
            "assert_expr",
            &["assert a"],
        ),
    ] {
        let mut parser = Parser::new(frigg_grammar_blood::LANGUAGE.into());
        let tree = parser.parse(source).unwrap();
        assert!(!tree.root_node().has_error(), "{source}");
        let nodes = tree.root_node().descendants();
        let nodes = nodes.filter(|node| node.kind() == kind);
        let found = nodes.map(|node| &source[node.byte_range()]);
        assert_eq!(found.collect::<Vec<_>>(), expected, "{source}");
    }
}

#[test]
fn blood_consecutive_assertions_keep_empty_constructors_as_receivers() {
    let source = r#"test "widths" {
    assert Row {}.cells.len() == 1
    assert Grid {}.cells.len() == 2
    assert Grid {}.cols.len() == 3
    assert Grid; {}.cols.len() == 3
    assert .Some(1) == expected
    assert ready()
    { run() }
    scope {}.done()
}"#;
    let language = frigg_grammar_blood::LANGUAGE.into();
    let tree = Parser::new(language).parse(source).unwrap();
    assert!(!tree.root_node().has_error());
    let captures = |pattern| {
        Query::new(language, pattern, Arc::default())
            .unwrap()
            .captures(&tree, source.as_bytes())
            .map(|capture| &source[capture.node.byte_range()])
            .collect::<Vec<_>>()
    };
    assert_eq!(
        captures("(member_expr object: (construct_expr) @receiver)"),
        ["Row {}", "Grid {}", "Grid {}"]
    );
    assert_eq!(
        captures("(assert_expr) @assertion"),
        [
            "assert Row {}.cells.len() == 1",
            "assert Grid {}.cells.len() == 2",
            "assert Grid {}.cols.len() == 3",
            "assert Grid",
            "assert .Some(1) == expected",
            "assert ready()",
        ]
    );
    assert_eq!(captures("(implicit_variant) @variant"), [".cols", ".Some"]);
    assert_eq!(captures("(scope_expr) @scope"), ["scope {}"]);
}

/// TypeScript 5.9 parses each of these.
#[test]
fn typescript_that_typescript_accepts_parses_without_errors() {
    let sources = [
        // Calls and templates with types.
        "const a = sql<{ id: number }>`select ${b}`, c = d ? e<F<G>>(h) : i;\n",
        "const a = await f<typeof import(\"b\")>(\"b\"), c = new D<E>`f`;\n",
        // Types.
        "let a: import(\"b\").C.D<E>[], f: typeof import(\"b\").g, h: keyof import(\"b\").I;\n",
        "let a = [b] as (typeof type)[], c: { new?: D; export: E };\n",
        "type A = `\\u{200B}${B extends C ? D : E}${(f: G) => H}\\n`;\n",
        "interface A<in out T, out U = V, in W extends X, const Y> {\n    (): T\n    <Z>(a: Z): Z\n    a: B\n    [b: string]: C\n}\n",
        // Classes.
        "class A<const in T> {\n    static accessor b = 1\n    override accessor c: D\n    a\n    <E>(f: E): void { }\n}\n",
        // Modules and declarations.
        "export type * as a from \"./a\";\nexport * from \"./b\" with { type: \"json\" };\n",
        "async function f() { for (await using a of b) { using c = d(); } using(e); }\n",
    ];
    let mut parser = Parser::new(frigg_grammar_typescript::LANGUAGE_TYPESCRIPT.into());
    let mut tsx = Parser::new(frigg_grammar_typescript::LANGUAGE_TSX.into());
    for source in sources {
        for parser in [&mut parser, &mut tsx] {
            let tree = parser.parse(source).unwrap();
            assert!(!tree.root_node().has_error(), "{source}");
        }
    }
    let sources = [
        // `&` starts a character reference only with a name and a `;`.
        "let a = <b c=\"d&e&&\" f='&amp;&'>g & h &amp; i&</b>;\n",
        // No comment, inside of a string.
        "let a = <b c=\"<!--d-->\" e=\"//\">// f</b>;\nlet g;\n",
        "let a = <B<C> d={<E,>(f: E) => f} />;\n",
    ];
    for source in sources {
        let tree = tsx.parse(source).unwrap();
        assert!(!tree.root_node().has_error(), "{source}");
    }
}

/// Error-free trees can still bind operands incorrectly or mistake comparisons for generic calls.
#[test]
fn typescript_expressions_bind_as_in_typescript() {
    let sources = [
        ("a < b!.c;", "member_expression", "b!.c"),
        ("!a.b!.c;", "member_expression", "a.b!.c"),
        ("a + b![0];", "subscript_expression", "b![0]"),
        ("a as B.C.D;", "as_expression", "a as B.C.D"),
        ("(c) => c as A.B.C;", "as_expression", "c as A.B.C"),
        ("a && b as C;", "as_expression", "b as C"),
        ("await a as B;", "await_expression", "await a"),
        ("await a<B>(c);", "call_expression", "a<B>(c)"),
        (
            "a = styled.div<B>`c`;",
            "call_expression",
            "styled.div<B>`c`",
        ),
        ("using a = b();", "variable_declarator", "a = b()"),
        ("a < b || c > (d);", "binary_expression", "c > (d)"),
    ];
    for language in [
        frigg_grammar_typescript::LANGUAGE_TYPESCRIPT,
        frigg_grammar_typescript::LANGUAGE_TSX,
    ] {
        let mut parser = Parser::new(language.into());
        for (source, kind, text) in sources {
            let tree = parser.parse(source).unwrap();
            let root = tree.root_node();
            assert!(!root.has_error(), "{source}");
            assert!(
                root.descendants()
                    .any(|node| node.kind() == kind && &source[node.byte_range()] == text),
                "{source}"
            );
        }
    }
}

/// Go 1.27 parses each of these.
#[test]
fn go_that_go_accepts_parses_without_errors() {
    // The argument of `new` can be a type or a value. A name is read as a type.
    let sources = [
        ("new(a)", "type_identifier"),
        ("new(a.b)", "qualified_type"),
        ("new(*a)", "pointer_type"),
        ("new(a[b])", "generic_type"),
        ("new([]a)", "slice_type"),
        ("new(func() a)", "function_type"),
        ("new(1)", "int_literal"),
        ("new(true)", "true"),
        ("new(a + 1)", "binary_expression"),
        ("new(a.b())", "call_expression"),
        ("new([]a{b})", "composite_literal"),
        ("new(a.b{c: 1})", "composite_literal"),
        ("new(func() a { return b })", "func_literal"),
        ("new(new(1))", "call_expression"),
    ];
    let mut parser = Parser::new(frigg_grammar_go::LANGUAGE.into());
    for (call, kind) in sources {
        let source = format!("package a\nvar b = {call}\n");
        let tree = parser.parse(&source).unwrap();
        let root = tree.root_node();
        assert!(!root.has_error(), "{source}");
        let mut nodes = root.descendants();
        let arguments = nodes.find(|node| node.kind() == "argument_list").unwrap();
        assert_eq!(
            arguments.named_children().next().unwrap().kind(),
            kind,
            "{source}"
        );
    }
    let source = "package a\nfunc (a *B[C]) d[E any, F ~int | G](e E) (F, error) { return }\n";
    let tree = parser.parse(source).unwrap();
    assert!(!tree.root_node().has_error());
    let mut nodes = tree.root_node().descendants();
    let method = nodes.find(|node| node.kind() == "method_declaration");
    let parameters = method.unwrap().child_by_field_name("type_parameters");
    let range = parameters.unwrap().byte_range();
    assert_eq!(&source[range], "[E any, F ~int | G]");
}
