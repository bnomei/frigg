//! Language-specific definition, extraction limit and PHP relation tests.

use crate::languages::resolve_php_target_evidence_edges;

use super::super::{SymbolsByFullName, extract_symbols_for_paths_with_root, order_by_name};
use super::support::*;

#[test]
fn symbols_rust_php_extracts_rust_definition_metadata() -> FriggResult<()> {
    let symbols = extract_symbols_from_source(
        SymbolLanguage::Rust,
        Path::new("fixtures/rust_symbols.rs"),
        rust_symbols_fixture(),
    )?;

    assert!(
        find_symbol(&symbols, SymbolKind::Module, "api", 1).is_some(),
        "expected rust module symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Struct, "User", 2).is_some(),
        "expected rust struct symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Enum, "Role", 3).is_some(),
        "expected rust enum symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Trait, "Repo", 4).is_some(),
        "expected rust trait symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Impl, "impl Repo for User", 5).is_some(),
        "expected rust impl symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Const, "LIMIT", 6).is_some(),
        "expected rust const symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Static, "NAME", 7).is_some(),
        "expected rust static symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::TypeAlias, "UserId", 8).is_some(),
        "expected rust type alias symbol"
    );
    let helper = find_symbol(&symbols, SymbolKind::Function, "helper", 9)
        .expect("expected rust function symbol");
    assert!(
        helper.stable_id.to_string().starts_with("sym-"),
        "expected stable symbol id prefix"
    );
    assert_eq!(*helper.path, *Path::new("fixtures/rust_symbols.rs"));
    assert_eq!(helper.line, helper.span.start_line);

    Ok(())
}

#[test]
fn symbols_rust_php_extracts_php_definition_metadata() -> FriggResult<()> {
    let symbols = extract_symbols_from_source(
        SymbolLanguage::Php,
        Path::new("fixtures/php_symbols.php"),
        php_symbols_fixture(),
    )?;

    assert!(
        find_symbol(&symbols, SymbolKind::Module, "App\\Models", 2).is_some(),
        "expected php namespace module symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Function, "top_level", 3).is_some(),
        "expected php top-level function symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Class, "User", 4).is_some(),
        "expected php class symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Property, "$name", 5).is_some(),
        "expected php property symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "save", 6).is_some(),
        "expected php method symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Constant, "LIMIT", 7).is_some(),
        "expected php constant symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Interface, "Repo", 9).is_some(),
        "expected php interface symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::PhpTrait, "Logs", 10).is_some(),
        "expected php trait symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::PhpEnum, "Status", 11).is_some(),
        "expected php enum symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::EnumCase, "Active", 12).is_some(),
        "expected php enum case symbol"
    );

    Ok(())
}

#[test]
fn symbols_blade_extracts_only_named_php_helpers_at_template_offsets() -> FriggResult<()> {
    let path = Path::new("resources/views/studio/links.blade.php");
    let source = r#"<script>function clientOnly() {}</script>
{{-- @php function commented() {} @endphp --}}
@verbatim @php function literal() {} @endphp @endverbatim
@@php function escaped() {} @@endphp
@php
if (!function_exists('iconLink')) {
    function iconLink($icon) { return $icon; }
}
// function ignored() {}
$text = 'function quoted() {}';
$callback = function () {};
$object = new class { public function method() {} };
function icon($name) { return iconLink($name); }
@endphp
{!! icon('github') !!}
é<?php function strp($url) { return $url; } ?>"#;
    let symbols = extract_symbols_from_source(SymbolLanguage::Blade, path, source)?;
    assert_eq!(
        symbols
            .iter()
            .map(|s| (s.kind, s.name.as_str(), s.line, s.span.start_column))
            .collect::<Vec<_>>(),
        [
            (SymbolKind::Module, "studio.links", 1, 1),
            (SymbolKind::Function, "iconLink", 7, 14),
            (SymbolKind::Function, "icon", 13, 10),
            (SymbolKind::Function, "strp", 16, 18),
        ]
    );
    let span = &symbols[1].span;
    assert_eq!(
        &source[span.start_byte..span.end_byte],
        "iconLink($icon) { return $icon; }"
    );
    Ok(())
}

#[test]
fn symbols_blade_extracts_view_component_and_template_metadata() -> FriggResult<()> {
    let path = Path::new("resources/views/components/dashboard/panel.blade.php");
    let symbols =
        extract_symbols_from_source(SymbolLanguage::Blade, path, blade_symbols_fixture())?;

    assert!(
        find_symbol(
            &symbols,
            SymbolKind::Module,
            "components.dashboard.panel",
            1
        )
        .is_some(),
        "expected blade view module symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Component, "dashboard.panel", 1).is_some(),
        "expected blade anonymous component symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Section, "hero", 1).is_some(),
        "expected blade section symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Property, "$title", 2).is_some(),
        "expected blade props symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Property, "$tone", 3).is_some(),
        "expected blade aware symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Slot, "icon", 4).is_some(),
        "expected blade named slot symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Component, "alert.banner", 5).is_some(),
        "expected x-component symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Component, "livewire:orders.table", 6).is_some(),
        "expected livewire tag symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Component, "livewire:stats-card", 7).is_some(),
        "expected @livewire directive symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Component, "flux:button", 8).is_some(),
        "expected flux tag symbol"
    );

    Ok(())
}

#[test]
fn symbols_typescript_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/typescript_symbols.ts");
    let symbols = extract_symbols_from_source(
        SymbolLanguage::TypeScript,
        path,
        typescript_symbols_fixture(),
    )?;

    assert!(
        find_symbol(&symbols, SymbolKind::Module, "Api", 1).is_some(),
        "expected TypeScript namespace/module symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Class, "User", 2).is_some(),
        "expected TypeScript class symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Property, "id", 3).is_some(),
        "expected TypeScript class field symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "save", 4).is_some(),
        "expected TypeScript method symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Interface, "Repository", 6).is_some(),
        "expected TypeScript interface symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "find", 7).is_some(),
        "expected TypeScript interface method symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Property, "status", 8).is_some(),
        "expected TypeScript interface property symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Enum, "Role", 10).is_some(),
        "expected TypeScript enum symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::TypeAlias, "UserId", 11).is_some(),
        "expected TypeScript type alias symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Function, "renderUser", 12).is_some(),
        "expected TypeScript arrow-function binding symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Const, "LIMIT", 13).is_some(),
        "expected TypeScript const binding symbol"
    );

    let bindings = extract_symbols_from_source(
        SymbolLanguage::TypeScript,
        path,
        "declare var version: string;\nexport declare let active: boolean;\nlet local = 1;\n",
    )?;
    assert!(find_symbol(&bindings, SymbolKind::Variable, "version", 1).is_some());
    assert!(find_symbol(&bindings, SymbolKind::Variable, "active", 2).is_some());
    assert!(bindings.iter().all(|symbol| symbol.name != "local"));

    let tsx_symbols = extract_symbols_from_source(
        SymbolLanguage::TypeScript,
        Path::new("fixtures/component.tsx"),
        typescript_tsx_fixture(),
    )?;
    assert!(
        find_symbol(&tsx_symbols, SymbolKind::Function, "App", 1).is_some(),
        "expected TSX component binding to be discoverable as a function symbol"
    );

    Ok(())
}

fn binding_metadata(symbols: &[SymbolDefinition]) -> Vec<(usize, SymbolKind, &str)> {
    symbols
        .iter()
        .filter(|symbol| {
            matches!(
                symbol.kind,
                SymbolKind::Static
                    | SymbolKind::Variable
                    | SymbolKind::Const
                    | SymbolKind::Constant
            )
        })
        .map(|symbol| (symbol.line, symbol.kind, symbol.name.as_str()))
        .collect()
}

#[test]
fn symbols_python_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/python_symbols.py");
    let symbols =
        extract_symbols_from_source(SymbolLanguage::Python, path, python_symbols_fixture())?;

    assert!(
        find_symbol(&symbols, SymbolKind::TypeAlias, "Alias", 1).is_some(),
        "expected Python type alias symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::TypeAlias, "Table", 8).is_some(),
        "expected Python type alias symbol with type parameters"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Class, "Service", 2).is_some(),
        "expected Python class symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "run", 3).is_some(),
        "expected Python method symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Function, "helper", 6).is_some(),
        "expected Python function symbol"
    );

    let bindings = concat!(
        "supported_pt_extensions: set[str] = {'.pt'}\n",
        "supported_pt_extensions = set()\n",
        "limit: typing.Final[int] = 3\n",
        "limit = 4\n",
        "MODEL_EXTENSIONS = set(supported_pt_extensions) | {'.gguf', '.onnx'}\n",
        "if debug:\n",
        "    cache = {}\n",
        "else:\n",
        "    cache = None\n",
        "MODEL_EXTENSIONS = set()\n",
        "config.limit: int = 4\n",
        "config.mode = 'fast'\n",
        "config['key'] = 1\n",
        "first, second = pair\n",
        "left = right = 0\n",
        "class Service:\n",
        "    field: int = 0\n",
        "    enabled = True\n",
        "    def run(self):\n",
        "        local: int = 1\n",
        "        result = local\n",
        "    field = 2\n",
        "class Other:\n",
        "    field: int\n",
        "    cache = {}\n",
        "    first = second = 0\n",
        "    config.limit = 5\n",
    );
    let symbols = extract_symbols_from_source(SymbolLanguage::Python, path, bindings)?;
    assert_eq!(
        symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Property)
            .map(|s| (s.line, s.name.as_str()))
            .collect::<Vec<_>>(),
        [(17, "field"), (18, "enabled"), (24, "field"), (25, "cache")]
    );
    assert_eq!(
        binding_metadata(&symbols),
        [
            (1, SymbolKind::Static, "supported_pt_extensions"),
            (3, SymbolKind::Const, "limit"),
            (5, SymbolKind::Static, "MODEL_EXTENSIONS"),
            (7, SymbolKind::Static, "cache"),
        ]
    );

    Ok(())
}

#[test]
fn symbols_go_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/go_symbols.go");
    let symbols = extract_symbols_from_source(SymbolLanguage::Go, path, go_symbols_fixture())?;

    assert!(
        find_symbol(&symbols, SymbolKind::Module, "main", 1).is_some(),
        "expected Go package symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Struct, "Service", 2).is_some(),
        "expected Go struct symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Interface, "Runner", 3).is_some(),
        "expected Go interface symbol"
    );
    assert!(find_symbol(&symbols, SymbolKind::Method, "Run", 3).is_some());
    assert!(
        find_symbol(&symbols, SymbolKind::TypeAlias, "ID", 4).is_some(),
        "expected Go type alias symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Constant, "Limit", 5).is_some(),
        "expected Go const symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Function, "helper", 6).is_some(),
        "expected Go function symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "Run", 7).is_some(),
        "expected Go method symbol"
    );

    let bindings = concat!(
        "package templates\n",
        "var bufPool = sync.Pool{}\n",
        "var (\n",
        "    sprigFuncMap = sprig.TxtFuncMap()\n",
        "    first, second int\n",
        ")\n",
        "const _, Limit = 0, 1\n",
        "func reset() { var local int; const max = 2; first = local }\n",
        "type Options struct { Budget func() int; X, Y int; _ int; Embedded }\n",
        "func use(o Options) int { return o.Budget() + o.X }\n",
    );
    let symbols = extract_symbols_from_source(SymbolLanguage::Go, path, bindings)?;
    assert_eq!(
        symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Field)
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["Budget", "X", "Y"]
    );
    assert_eq!(
        binding_metadata(&symbols),
        [
            (2, SymbolKind::Variable, "bufPool"),
            (4, SymbolKind::Variable, "sprigFuncMap"),
            (5, SymbolKind::Variable, "first"),
            (5, SymbolKind::Variable, "second"),
            (7, SymbolKind::Constant, "Limit"),
        ]
    );

    Ok(())
}

#[test]
fn symbols_kotlin_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/kotlin_symbols.kt");
    let symbols =
        extract_symbols_from_source(SymbolLanguage::Kotlin, path, kotlin_symbols_fixture())?;

    assert!(
        find_symbol(&symbols, SymbolKind::Enum, "Role", 1).is_some(),
        "expected Kotlin enum symbol"
    );
    assert!(find_symbol(&symbols, SymbolKind::EnumCase, "Admin", 1).is_some());
    assert!(
        find_symbol(&symbols, SymbolKind::Class, "Service", 2).is_some(),
        "expected Kotlin class symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Property, "name", 3).is_some(),
        "expected Kotlin property symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "run", 4).is_some(),
        "expected Kotlin method symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::TypeAlias, "Alias", 6).is_some(),
        "expected Kotlin type alias symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Function, "helper", 7).is_some(),
        "expected Kotlin top-level function symbol"
    );
    let symbols = extract_symbols_from_source(
        SymbolLanguage::Kotlin,
        path,
        "interface Tasks {\n    fun load()\n}\nclass Store : Tasks {\n    companion object Factory\n}\ndata object Loading : Tasks\n",
    )?;
    assert!(find_symbol(&symbols, SymbolKind::Interface, "Tasks", 1).is_some());
    assert!(find_symbol(&symbols, SymbolKind::Class, "Store", 4).is_some());
    assert!(find_symbol(&symbols, SymbolKind::Object, "Factory", 5).is_some());
    assert!(find_symbol(&symbols, SymbolKind::Object, "Loading", 7).is_some());

    let source = concat!(
        "class TaskRepository @Inject constructor(\n",
        "    @DefaultDispatcher private val dispatcher: CoroutineDispatcher,\n",
        "    @Named(\"val\") label: String,\n",
        "    var active: CoroutineDispatcher = dispatcher,\n",
        ") {\n",
        "    val label = label\n",
        "}\n",
    );
    let symbols = extract_symbols_from_source(SymbolLanguage::Kotlin, path, source)?;
    assert_eq!(
        symbols
            .iter()
            .map(|symbol| (symbol.line, symbol.kind, symbol.name.as_str()))
            .collect::<Vec<_>>(),
        [
            (1, SymbolKind::Class, "TaskRepository"),
            (2, SymbolKind::Property, "dispatcher"),
            (4, SymbolKind::Property, "active"),
            (6, SymbolKind::Property, "label"),
        ]
    );

    Ok(())
}

#[test]
fn symbols_java_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/java_symbols.java");
    let symbols = extract_symbols_from_source(SymbolLanguage::Java, path, java_symbols_fixture())?;

    assert!(
        find_symbol(&symbols, SymbolKind::Module, "com.example.app", 1).is_some(),
        "expected Java package symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Enum, "Role", 2).is_some(),
        "expected Java enum symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::EnumCase, "Admin", 2).is_some(),
        "expected Java enum case symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Class, "Service", 3).is_some(),
        "expected Java class symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Constant, "LIMIT", 4).is_some(),
        "expected Java constant symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Property, "name", 5).is_some(),
        "expected Java property symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "Service", 6).is_some(),
        "expected Java constructor symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "run", 7).is_some(),
        "expected Java method symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Interface, "Runner", 9).is_some(),
        "expected Java interface symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "find", 10).is_some(),
        "expected Java interface method symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Interface, "Marker", 12).is_some(),
        "expected Java annotation type symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "value", 13).is_some(),
        "expected Java annotation element symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Class, "Alias", 15).is_some(),
        "expected Java record symbol"
    );

    Ok(())
}

#[test]
fn symbols_lua_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/lua_symbols.lua");
    let symbols = extract_symbols_from_source(SymbolLanguage::Lua, path, lua_symbols_fixture())?;

    assert!(
        find_symbol(&symbols, SymbolKind::Function, "run", 1).is_some(),
        "expected Lua dotted function symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "save", 4).is_some(),
        "expected Lua method symbol"
    );

    Ok(())
}

#[test]
fn symbols_blood_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/blood_symbols.blood");
    let symbols =
        extract_symbols_from_source(SymbolLanguage::Blood, path, blood_symbols_fixture())?;

    let found = symbols
        .iter()
        .map(|symbol| (symbol.span.start_line, symbol.kind, symbol.name.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            (1, SymbolKind::Module, "shop.cart"),
            (2, SymbolKind::Struct, "Line"),
            (2, SymbolKind::Field, "sku"),
            (2, SymbolKind::Field, "qty"),
            (3, SymbolKind::Enum, "Status"),
            (3, SymbolKind::EnumCase, "Open"),
            (3, SymbolKind::EnumCase, "Paid"),
            (3, SymbolKind::Field, "at"),
            (4, SymbolKind::TypeAlias, "Percent"),
            (5, SymbolKind::Const, "LIMIT"),
            (6, SymbolKind::Trait, "Priced"),
            (6, SymbolKind::Method, "total"),
            (7, SymbolKind::Impl, "impl Priced for Line"),
            (7, SymbolKind::Method, "total"),
            (8, SymbolKind::Interface, "Store"),
            (8, SymbolKind::Method, "load"),
            (9, SymbolKind::Class, "Memory"),
            (9, SymbolKind::Method, "load"),
            (10, SymbolKind::Method, "discount"),
            (11, SymbolKind::Function, "split"),
            (12, SymbolKind::Function, "test \"adds a line\""),
        ]
    );
    let line = &symbols[1];
    assert_eq!(
        line.span.start_column, 15,
        "a span starts after its attributes"
    );

    Ok(())
}

/// The indexer caps Blood declarations per file; an oversized source yields no outline.
#[test]
fn symbols_blood_leaves_out_what_no_project_contains() -> FriggResult<()> {
    let count = |source: &str| -> FriggResult<usize> {
        let path = Path::new("generated.blood");
        Ok(extract_symbols_from_source(SymbolLanguage::Blood, path, source)?.len())
    };
    assert_eq!(
        count(&format!("enum E {{ {}B }}", "A,".repeat(65_534)))?,
        65_536
    );
    assert_eq!(
        count(&format!("enum E {{ {}B }}", "A,".repeat(65_535)))?,
        65_536
    );
    let larger = "fn f() {}\n".repeat(crate::settings::DEFAULT_MAX_FILE_BYTES / 10 + 1);
    assert_eq!(count(&larger)?, 0);
    Ok(())
}

#[test]
fn symbols_goose_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/goose_symbols.goose");
    let symbols =
        extract_symbols_from_source(SymbolLanguage::Goose, path, goose_symbols_fixture())?;

    let found = symbols
        .iter()
        .map(|symbol| (symbol.span.start_line, symbol.kind, symbol.name.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            (1, SymbolKind::Module, "shop"),
            (2, SymbolKind::Struct, "Line"),
            (3, SymbolKind::Enum, "Status"),
            (3, SymbolKind::EnumCase, "Open"),
            (3, SymbolKind::EnumCase, "Paid"),
            (4, SymbolKind::TypeAlias, "Lines"),
            (5, SymbolKind::Const, "LIMIT"),
            (6, SymbolKind::Static, "first"),
            (7, SymbolKind::Function, "one"),
            (9, SymbolKind::Function, "two"),
            (13, SymbolKind::Function, "getpid"),
            (15, SymbolKind::Function, "open"),
        ]
    );

    Ok(())
}

#[test]
fn symbols_nim_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/nim_symbols.nim");
    let symbols = extract_symbols_from_source(SymbolLanguage::Nim, path, nim_symbols_fixture())?;

    assert!(
        find_symbol(&symbols, SymbolKind::Struct, "Service", 1).is_some(),
        "expected Nim object symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Enum, "Mode", 2).is_some(),
        "expected Nim enum-like type symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::EnumCase, "Ready", 3).is_some(),
        "expected bare Nim enum member"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Function, "helper", 4).is_some(),
        "expected Nim proc symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Method, "run", 6).is_some(),
        "expected Nim method symbol"
    );

    let exported = concat!(
        "type Trie* = object\n",
        "proc toTrie*(text: string): Trie = discard\n",
        "proc `*`*(a, b: Trie): Trie = a\n",
    );
    let symbols = extract_symbols_from_source(SymbolLanguage::Nim, path, exported)?;
    let names = symbols.iter().map(|symbol| symbol.name.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["Trie", "toTrie", "`*`"]);

    let bindings = concat!(
        "const\n",
        "  UnclosedTags* = [\"br\", \"hr\"]\n",
        "  SvgElements* = [\"animate\"]\n",
        "var first*, second: int\n",
        "let (width, _) = size()\n",
        "proc reset() =\n",
        "  const local = 1\n",
        "  var counter = local\n",
        "  first = counter\n",
        "  when debug:\n",
        "    const hidden = 2\n",
        "when enabled:\n",
        "  const\n",
        "    Public* = 3\n",
        "elif fallback:\n",
        "  let defaultValue* = 4\n",
        "else:\n",
        "  when other:\n",
        "    var last* = 5\n",
    );
    let symbols = extract_symbols_from_source(SymbolLanguage::Nim, path, bindings)?;
    assert_eq!(
        binding_metadata(&symbols),
        [
            (2, SymbolKind::Const, "UnclosedTags"),
            (3, SymbolKind::Const, "SvgElements"),
            (4, SymbolKind::Static, "first"),
            (4, SymbolKind::Static, "second"),
            (5, SymbolKind::Static, "width"),
            (14, SymbolKind::Const, "Public"),
            (16, SymbolKind::Static, "defaultValue"),
            (19, SymbolKind::Static, "last"),
        ]
    );

    Ok(())
}

#[test]
fn symbols_nim_fields_use_individual_names_in_module_types_only() -> FriggResult<()> {
    let source = r#"type
  Entry*[T] = ref object of RootObj
    first*, second {.deprecated.}: T
    _, `type`*: int
    callback: proc (arg: int): string
    details: tuple[inner: int]
    case active*: bool
    of true:
      when windows:
        handle*: int
      elif posix: fd: cint
      else: other: int
    else: discard
  Link = ptr object
    next*: Link
  Pair = tuple[left, right: int]
  Values = tuple[int, string]
  Mode = enum idle, busy
var global: tuple[part: string]
proc read(param: Entry[int]): tuple[resultPart: int] =
  when debug:
    type Local = object
      hidden: int
  let local = param.first
  discard
"#;
    let symbols =
        extract_symbols_from_source(SymbolLanguage::Nim, Path::new("fields.nim"), source)?;
    let fields = symbols
        .iter()
        .filter(|symbol| symbol.kind == SymbolKind::Field);
    let names = fields.map(|symbol| {
        let span = &symbol.span;
        assert_eq!(&source[span.start_byte..span.end_byte], symbol.name);
        assert_eq!(span.end_line, span.start_line);
        assert_eq!(span.end_column, span.start_column + symbol.name.len());
        symbol.name.as_str()
    });
    assert_eq!(
        names.collect::<Vec<_>>(),
        [
            "first", "second", "`type`", "callback", "details", "active", "handle", "fd", "other",
            "next", "left", "right"
        ]
    );
    Ok(())
}

#[test]
fn symbols_roc_extracts_definition_metadata() -> FriggResult<()> {
    let path = Path::new("fixtures/roc_symbols.roc");
    let symbols = extract_symbols_from_source(SymbolLanguage::Roc, path, roc_symbols_fixture())?;

    assert!(
        find_symbol(&symbols, SymbolKind::TypeAlias, "UserId", 1).is_some(),
        "expected Roc nominal type symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Const, "id", 3).is_some(),
        "expected Roc value symbol"
    );
    assert!(
        find_symbol(&symbols, SymbolKind::Function, "greet", 4).is_some(),
        "expected Roc function value symbol"
    );

    // Platform-provided `print!` has only a signature. Reassignment does not redeclare `$m`.
    let methods = concat!(
        "Console := [].{\n",
        "    print! : Str => {}\n",
        "    twice : U64 -> U64\n",
        "    twice = |n| {\n",
        "        var $m = n\n",
        "        $m = $m + n\n",
        "        $m\n",
        "    }\n",
        "    is_eq : _\n",
        "}\n",
        "Ok(first) = parse(text)\n",
        "{ name, size: _ } = first\n",
        "{ size } = first\n",
        "a.Showable : where [a.to_str : a -> Str]\n",
        "State := [Open, Failed(Str)].{}\n",
        "Open : { id : U64 }\n",
        "check : Open -> [Failed(Str)]\n",
    );
    let symbols = extract_symbols_from_source(SymbolLanguage::Roc, path, methods)?;
    let symbols = symbols
        .iter()
        .map(|symbol| (symbol.kind, symbol.name.as_str(), symbol.line));
    assert_eq!(
        symbols.collect::<Vec<_>>(),
        [
            (SymbolKind::TypeAlias, "Console", 1),
            (SymbolKind::Function, "print!", 2),
            (SymbolKind::Function, "twice", 4),
            (SymbolKind::Const, "$m", 5),
            (SymbolKind::Function, "is_eq", 9),
            (SymbolKind::Const, "first", 11),
            (SymbolKind::Const, "name", 12),
            (SymbolKind::Const, "size", 13),
            (SymbolKind::TypeAlias, "Showable", 14),
            (SymbolKind::TypeAlias, "State", 15),
            (SymbolKind::EnumCase, "Open", 15),
            (SymbolKind::EnumCase, "Failed", 15),
            (SymbolKind::TypeAlias, "Open", 16),
            (SymbolKind::Function, "check", 17),
            (SymbolKind::EnumCase, "Failed", 17),
        ]
    );

    Ok(())
}

#[test]
fn php_source_evidence_extracts_canonical_type_target_and_literal_metadata() -> FriggResult<()> {
    let path = Path::new("src/OrderListener.php");
    let source = php_source_evidence_fixture();
    let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, source)?;
    let evidence = extract_php_source_evidence_from_source(path, source, &symbols)?;

    let class_symbol = symbols
        .iter()
        .find(|symbol| symbol.kind == SymbolKind::Class && symbol.name == "OrderListener")
        .expect("expected class symbol for php evidence fixture");
    let method_symbol = symbols
        .iter()
        .find(|symbol| symbol.kind == SymbolKind::Method && symbol.name == "boot")
        .expect("expected method symbol for php evidence fixture");

    assert_eq!(
        evidence
            .canonical_names_by_stable_id
            .get(&class_symbol.stable_id),
        Some(&"App\\Listeners\\OrderListener".to_owned())
    );
    assert_eq!(
        evidence
            .canonical_names_by_stable_id
            .get(&method_symbol.stable_id),
        Some(&"App\\Listeners\\OrderListener::boot".to_owned())
    );
    assert!(
        evidence.type_evidence.iter().any(|entry| {
            entry.kind == PhpTypeEvidenceKind::PromotedProperty
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
        }),
        "expected promoted-property type evidence for aliased contract handler"
    );
    assert!(
        evidence.type_evidence.iter().any(|entry| {
            entry.kind == PhpTypeEvidenceKind::Parameter
                && entry.target_canonical_name == "App\\Contracts\\Dispatcher"
        }),
        "expected parameter type evidence for imported dispatcher type"
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::Attribute
                && entry.target_canonical_name == "App\\Attributes\\AsListener"
        }),
        "expected attribute target evidence for class and method attributes"
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::Instantiation
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
        }),
        "expected instantiation target evidence"
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::ClassString
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
        }),
        "expected class-string target evidence"
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::CallableLiteral
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
                && entry.target_member_name.as_deref() == Some("handle")
        }),
        "expected callable-literal target evidence"
    );
    assert!(
        evidence.literal_evidence.iter().any(|entry| {
            entry.array_keys == vec!["queue".to_owned()] && entry.named_arguments.is_empty()
        }),
        "expected literal array-key evidence"
    );
    assert!(
        evidence.literal_evidence.iter().any(|entry| {
            entry.array_keys.is_empty() && entry.named_arguments == vec!["handler".to_owned()]
        }),
        "expected named-argument evidence"
    );

    Ok(())
}

#[test]
fn php_source_evidence_does_not_leak_named_class_scope_into_anonymous_class() -> FriggResult<()> {
    let path = Path::new("src/Registry.php");
    let source = r#"<?php
namespace App;

class Registry {
    public function factory(): object {
        return new class {
            public function build(): self {
                return new self();
            }
        };
    }
}
"#;
    let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, source)?;
    let evidence = extract_php_source_evidence_from_source(path, source, &symbols)?;

    assert!(
        !evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::Instantiation
                && entry.target_canonical_name == "App\\Registry"
        }),
        "anonymous-class self/static must not resolve to the enclosing named class"
    );
    assert!(
        !evidence
            .canonical_names_by_stable_id
            .values()
            .any(|canonical_name| canonical_name == "App\\Registry::build"),
        "anonymous-class methods must not be canonicalized under the enclosing named class"
    );

    Ok(())
}

#[test]
fn php_source_evidence_resolves_aliases_per_namespace_block() -> FriggResult<()> {
    let path = Path::new("src/MultiNamespace.php");
    let source = "<?php\n\
namespace App\\A {\n\
    use Vendor\\One\\Target;\n\
    class AlphaService {\n\
        public function run(): void { new Target(); }\n\
    }\n\
}\n\
namespace App\\B {\n\
    use Vendor\\Two\\Target;\n\
    class BetaService {\n\
        public function run(): void { new Target(); }\n\
    }\n\
}\n";
    let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, source)?;
    let evidence = extract_php_source_evidence_from_source(path, source, &symbols)?;

    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::Instantiation
                && entry.target_canonical_name == "Vendor\\One\\Target"
        }),
        "App\\A new Target() should resolve to Vendor\\One\\Target; got: {:?}",
        evidence.target_evidence
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::Instantiation
                && entry.target_canonical_name == "Vendor\\Two\\Target"
        }),
        "App\\B new Target() should resolve to Vendor\\Two\\Target; got: {:?}",
        evidence.target_evidence
    );

    Ok(())
}

#[test]
fn php_source_evidence_of_a_deeply_nested_file_fits_a_small_stack() -> FriggResult<()> {
    let (open, close) = ("[".repeat(5_000), "]".repeat(5_000));
    let source = format!(
        "<?php\n\
         namespace App;\n\
         class Service {{\n\
             public function run() {{\n\
                 $all = {open}new class {{ function build() {{ return new Inner(); }} }}{close};\n\
                 return new Target();\n\
             }}\n\
         }}\n\
         function after() {{ return new Late(); }}\n"
    );
    let owners = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || -> FriggResult<BTreeMap<String, String>> {
            let path = Path::new("src/Service.php");
            let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, &source)?;
            let evidence = extract_php_source_evidence_from_source(path, &source, &symbols)?;
            Ok(evidence
                .target_evidence
                .into_iter()
                .filter_map(|target| {
                    let owner = symbols.iter().find(|symbol| {
                        Some(&symbol.stable_id) == target.owner_symbol_id.as_ref()
                    })?;
                    Some((target.target_canonical_name, owner.name.clone()))
                })
                .collect())
        })
        .expect("the thread should start")
        .join()
        .expect("the thread should finish")?;

    let expected = [
        ("App\\Inner", "build"),
        ("App\\Late", "after"),
        ("App\\Target", "run"),
    ];
    assert_eq!(
        owners,
        BTreeMap::from(expected.map(|(target, owner)| (target.to_owned(), owner.to_owned())))
    );

    Ok(())
}

#[test]
fn blade_source_evidence_extracts_relations_livewire_wire_and_flux_hints() -> FriggResult<()> {
    let path = Path::new("resources/views/dashboard/show.blade.php");
    let source = blade_source_evidence_fixture();
    let symbols = extract_symbols_from_source(SymbolLanguage::Blade, path, source)?;
    let evidence = extract_blade_source_evidence_from_source(source, &symbols);

    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::Extends
                && relation.target_name == "layouts.app"
                && relation.target_symbol_kind == SymbolKind::Module
        }),
        "expected @extends relation evidence"
    );
    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::Include
                && relation.target_name == "partials.flash"
                && relation.target_symbol_kind == SymbolKind::Module
        }),
        "expected @include relation evidence"
    );
    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::Component
                && relation.target_name == "alert.banner"
                && relation.target_symbol_kind == SymbolKind::Component
        }),
        "expected x-component relation evidence"
    );
    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::DynamicComponent
                && relation.target_name == "panels.metric"
                && relation.target_symbol_kind == SymbolKind::Component
        }),
        "expected normalized dynamic-component relation evidence"
    );
    assert_eq!(
        evidence.livewire_components,
        vec!["orders.table".to_owned(), "stats-card".to_owned()]
    );
    assert_eq!(
        evidence.wire_directives,
        vec!["wire:click".to_owned(), "wire:model.live".to_owned()]
    );
    assert_eq!(evidence.flux_components, vec!["flux:button".to_owned()]);
    assert!(evidence.flux_hints.contains_key("flux:button"));

    Ok(())
}

#[test]
fn php_declaration_relations_extract_extends_and_implements_deterministically() -> FriggResult<()> {
    let source = "<?php\n\
             interface ProviderInterface {}\n\
             interface ExtendedProviderInterface extends ProviderInterface, BaseProviderInterface {}\n\
             class ListCompletionProvider implements ProviderInterface {}\n\
             class EnumCompletionProvider extends ListCompletionProvider implements ProviderInterface {}\n\
             enum UserIdCompletionProvider implements ProviderInterface {}\n";
    let path = Path::new("fixtures/php_relations.php");
    let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, source)?;
    let relations =
        extract_php_source_evidence_from_source(path, source, &symbols)?.declaration_relations;

    assert_eq!(
        relations,
        vec![
            PhpDeclarationRelation {
                source_kind: SymbolKind::Class,
                source_name: "EnumCompletionProvider".to_owned(),
                source_line: 5,
                target_name: "ListCompletionProvider".to_owned(),
                relation: RelationKind::Extends,
            },
            PhpDeclarationRelation {
                source_kind: SymbolKind::Class,
                source_name: "EnumCompletionProvider".to_owned(),
                source_line: 5,
                target_name: "ProviderInterface".to_owned(),
                relation: RelationKind::Implements,
            },
            PhpDeclarationRelation {
                source_kind: SymbolKind::Class,
                source_name: "ListCompletionProvider".to_owned(),
                source_line: 4,
                target_name: "ProviderInterface".to_owned(),
                relation: RelationKind::Implements,
            },
            PhpDeclarationRelation {
                source_kind: SymbolKind::Interface,
                source_name: "ExtendedProviderInterface".to_owned(),
                source_line: 3,
                target_name: "BaseProviderInterface".to_owned(),
                relation: RelationKind::Extends,
            },
            PhpDeclarationRelation {
                source_kind: SymbolKind::Interface,
                source_name: "ExtendedProviderInterface".to_owned(),
                source_line: 3,
                target_name: "ProviderInterface".to_owned(),
                relation: RelationKind::Extends,
            },
            PhpDeclarationRelation {
                source_kind: SymbolKind::PhpEnum,
                source_name: "UserIdCompletionProvider".to_owned(),
                source_line: 6,
                target_name: "ProviderInterface".to_owned(),
                relation: RelationKind::Implements,
            },
        ]
    );

    Ok(())
}

#[test]
fn php_source_evidence_extracts_canonical_names_types_targets_and_literals() -> FriggResult<()> {
    let path = Path::new("src/OrderListener.php");
    let source = php_source_evidence_fixture();
    let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, source)?;
    let evidence = extract_php_source_evidence_from_source(path, source, &symbols)?;

    let canonical_names = evidence
        .canonical_names_by_stable_id
        .values()
        .cloned()
        .collect::<Vec<_>>();
    assert!(
        canonical_names
            .iter()
            .any(|name| name == "App\\Listeners\\OrderListener"),
        "expected canonical class name in php evidence"
    );
    assert!(
        canonical_names
            .iter()
            .any(|name| name == "App\\Listeners\\OrderListener::boot"),
        "expected canonical method name in php evidence"
    );
    assert!(
        canonical_names
            .iter()
            .any(|name| name == "App\\Listeners\\OrderListener::$dispatcher"),
        "expected canonical property name in php evidence"
    );

    let type_targets = evidence
        .type_evidence
        .iter()
        .map(|entry| entry.target_canonical_name.as_str())
        .collect::<Vec<_>>();
    assert!(
        type_targets.contains(&"App\\Contracts\\Dispatcher"),
        "expected dispatcher type evidence"
    );
    assert!(
        type_targets.contains(&"App\\Handlers\\OrderHandler"),
        "expected handler type evidence"
    );
    assert!(
        type_targets.contains(&"App\\Exceptions\\OrderException"),
        "expected catch type evidence"
    );

    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::Attribute
                && entry.target_canonical_name == "App\\Attributes\\AsListener"
        }),
        "expected attribute target evidence"
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::ClassString
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
        }),
        "expected class-string target evidence"
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::Instantiation
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
        }),
        "expected instantiation target evidence"
    );
    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::CallableLiteral
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
                && entry.target_member_name.as_deref() == Some("handle")
        }),
        "expected callable-literal target evidence"
    );

    assert!(
        evidence
            .literal_evidence
            .iter()
            .any(|entry| { entry.array_keys == vec!["queue".to_owned()] }),
        "expected literal array-key evidence"
    );
    assert!(
        evidence
            .literal_evidence
            .iter()
            .any(|entry| { entry.named_arguments == vec!["handler".to_owned()] }),
        "expected named-argument evidence"
    );

    Ok(())
}

#[test]
fn php_source_evidence_extracts_callable_literal_targets_from_nested_listener_arrays()
-> FriggResult<()> {
    let path = Path::new("src/OrderListener.php");
    let source = "<?php\n\
         namespace App\\Listeners;\n\
         use App\\Handlers\\OrderHandler;\n\
         class OrderListener {\n\
             public function handlers(): array {\n\
                 return [[OrderHandler::class, 'handle']];\n\
             }\n\
         }\n";
    let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, source)?;
    let evidence = extract_php_source_evidence_from_source(path, source, &symbols)?;

    assert!(
        evidence.target_evidence.iter().any(|entry| {
            entry.kind == PhpTargetEvidenceKind::CallableLiteral
                && entry.target_canonical_name == "App\\Handlers\\OrderHandler"
                && entry.target_member_name.as_deref() == Some("handle")
        }),
        "expected callable-literal target evidence for nested listener arrays"
    );

    Ok(())
}

#[test]
fn php_source_evidence_resolves_nested_callable_literal_edges() -> FriggResult<()> {
    let handler_path = Path::new("src/Handlers/OrderHandler.php");
    let handler_source = "<?php\n\
         namespace App\\Handlers;\n\
         class OrderHandler {\n\
             public function handle(): void {}\n\
         }\n";
    let listener_path = Path::new("src/Listeners/OrderListener.php");
    let listener_source = "<?php\n\
         namespace App\\Listeners;\n\
         use App\\Handlers\\OrderHandler;\n\
         class OrderListener {\n\
             public function handlers(): array {\n\
                 return [[OrderHandler::class, 'handle']];\n\
             }\n\
         }\n";

    let mut symbols =
        extract_symbols_from_source(SymbolLanguage::Php, handler_path, handler_source)?;
    symbols.extend(extract_symbols_from_source(
        SymbolLanguage::Php,
        listener_path,
        listener_source,
    )?);
    let handler_evidence =
        extract_php_source_evidence_from_source(handler_path, handler_source, &symbols)?;
    let listener_evidence =
        extract_php_source_evidence_from_source(listener_path, listener_source, &symbols)?;

    let symbol_index_by_stable_id = symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| (symbol.stable_id, index))
        .collect::<BTreeMap<_, _>>();
    let mut canonical_names_by_stable_id = handler_evidence.canonical_names_by_stable_id.clone();
    canonical_names_by_stable_id.extend(listener_evidence.canonical_names_by_stable_id.clone());
    let full_names = symbols
        .iter()
        .map(|symbol| {
            let name = canonical_names_by_stable_id.get(&symbol.stable_id)?;
            Some(name.as_str().into())
        })
        .collect::<Vec<_>>();
    let named = (0..symbols.len()).filter(|position| full_names[*position].is_some());
    let positions_by_name = order_by_name(full_names.as_slice(), named);

    let edges = resolve_php_target_evidence_edges(
        &symbols,
        |id| symbol_index_by_stable_id.get(&id).copied(),
        SymbolsByFullName::new(&full_names, &positions_by_name),
        &listener_evidence,
    );
    let handler_method = symbols
        .iter()
        .find(|symbol| {
            symbol.kind == SymbolKind::Method
                && symbol.name == "handle"
                && *symbol.path == *handler_path
        })
        .expect("expected handler method symbol");
    let listener_method = symbols
        .iter()
        .find(|symbol| {
            symbol.kind == SymbolKind::Method
                && symbol.name == "handlers"
                && *symbol.path == *listener_path
        })
        .expect("expected listener method symbol");

    assert!(
        edges
            .iter()
            .any(|(source_symbol_index, target_symbol_index, relation)| {
                *relation == RelationKind::RefersTo
                    && symbols[*source_symbol_index].stable_id == listener_method.stable_id
                    && symbols[*target_symbol_index].stable_id == handler_method.stable_id
            }),
        "expected nested callable-literal evidence to resolve listener->handler method edge"
    );

    Ok(())
}

#[test]
fn blade_source_evidence_extracts_relations_and_ui_metadata() -> FriggResult<()> {
    let path = Path::new("resources/views/dashboard/index.blade.php");
    let source = blade_source_evidence_fixture();
    let symbols = extract_symbols_from_source(SymbolLanguage::Blade, path, source)?;
    let evidence = extract_blade_source_evidence_from_source(source, &symbols);

    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::Extends
                && relation.target_name == "layouts.app"
                && relation.target_symbol_kind == SymbolKind::Module
        }),
        "expected @extends relation evidence"
    );
    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::Include && relation.target_name == "partials.flash"
        }),
        "expected @include relation evidence"
    );
    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::Yield
                && relation.target_name == "hero"
                && relation.target_symbol_kind == SymbolKind::Section
        }),
        "expected @yield relation evidence"
    );
    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::Component
                && relation.target_name == "alert.banner"
                && relation.target_symbol_kind == SymbolKind::Component
        }),
        "expected x-component relation evidence"
    );
    assert!(
        evidence.relations.iter().any(|relation| {
            relation.kind == BladeRelationKind::DynamicComponent
                && relation.target_name == "panels.metric"
                && relation.target_symbol_kind == SymbolKind::Component
        }),
        "expected x-dynamic-component relation evidence"
    );
    assert_eq!(
        evidence.livewire_components,
        vec!["orders.table".to_owned(), "stats-card".to_owned()]
    );
    assert_eq!(
        evidence.wire_directives,
        vec!["wire:click".to_owned(), "wire:model.live".to_owned()]
    );
    assert_eq!(evidence.flux_components, vec!["flux:button".to_owned()]);
    assert!(
        evidence.flux_hints.contains_key("flux:button"),
        "expected offline flux registry hints for flux:button"
    );

    Ok(())
}

#[test]
fn symbols_supported_language_extraction_is_deterministic() -> FriggResult<()> {
    let first = extract_symbols_from_source(
        SymbolLanguage::Rust,
        Path::new("fixtures/rust_symbols.rs"),
        rust_symbols_fixture(),
    )?;
    let second = extract_symbols_from_source(
        SymbolLanguage::Rust,
        Path::new("fixtures/rust_symbols.rs"),
        rust_symbols_fixture(),
    )?;
    let third = extract_symbols_from_source(
        SymbolLanguage::Php,
        Path::new("fixtures/php_symbols.php"),
        php_symbols_fixture(),
    )?;
    let fourth = extract_symbols_from_source(
        SymbolLanguage::Php,
        Path::new("fixtures/php_symbols.php"),
        php_symbols_fixture(),
    )?;
    let fifth = extract_symbols_from_source(
        SymbolLanguage::TypeScript,
        Path::new("fixtures/typescript_symbols.ts"),
        typescript_symbols_fixture(),
    )?;
    let sixth = extract_symbols_from_source(
        SymbolLanguage::TypeScript,
        Path::new("fixtures/typescript_symbols.ts"),
        typescript_symbols_fixture(),
    )?;
    let seventh = extract_symbols_from_source(
        SymbolLanguage::Python,
        Path::new("fixtures/python_symbols.py"),
        python_symbols_fixture(),
    )?;
    let eighth = extract_symbols_from_source(
        SymbolLanguage::Python,
        Path::new("fixtures/python_symbols.py"),
        python_symbols_fixture(),
    )?;
    let ninth = extract_symbols_from_source(
        SymbolLanguage::Go,
        Path::new("fixtures/go_symbols.go"),
        go_symbols_fixture(),
    )?;
    let tenth = extract_symbols_from_source(
        SymbolLanguage::Go,
        Path::new("fixtures/go_symbols.go"),
        go_symbols_fixture(),
    )?;
    let eleventh = extract_symbols_from_source(
        SymbolLanguage::Kotlin,
        Path::new("fixtures/kotlin_symbols.kt"),
        kotlin_symbols_fixture(),
    )?;
    let twelfth = extract_symbols_from_source(
        SymbolLanguage::Kotlin,
        Path::new("fixtures/kotlin_symbols.kt"),
        kotlin_symbols_fixture(),
    )?;
    let thirteenth = extract_symbols_from_source(
        SymbolLanguage::Lua,
        Path::new("fixtures/lua_symbols.lua"),
        lua_symbols_fixture(),
    )?;
    let fourteenth = extract_symbols_from_source(
        SymbolLanguage::Lua,
        Path::new("fixtures/lua_symbols.lua"),
        lua_symbols_fixture(),
    )?;
    let fifteenth = extract_symbols_from_source(
        SymbolLanguage::Nim,
        Path::new("fixtures/nim_symbols.nim"),
        nim_symbols_fixture(),
    )?;
    let sixteenth = extract_symbols_from_source(
        SymbolLanguage::Nim,
        Path::new("fixtures/nim_symbols.nim"),
        nim_symbols_fixture(),
    )?;
    let seventeenth = extract_symbols_from_source(
        SymbolLanguage::Roc,
        Path::new("fixtures/roc_symbols.roc"),
        roc_symbols_fixture(),
    )?;
    let eighteenth = extract_symbols_from_source(
        SymbolLanguage::Roc,
        Path::new("fixtures/roc_symbols.roc"),
        roc_symbols_fixture(),
    )?;

    assert_eq!(first, second);
    assert_eq!(third, fourth);
    assert_eq!(fifth, sixth);
    assert_eq!(seventh, eighth);
    assert_eq!(ninth, tenth);
    assert_eq!(eleventh, twelfth);
    assert_eq!(thirteenth, fourteenth);
    assert_eq!(fifteenth, sixteenth);
    assert_eq!(seventeenth, eighteenth);
    Ok(())
}

#[test]
fn symbols_repository_relative_identity_is_root_independent_but_path_sensitive() -> FriggResult<()>
{
    let first_root = temp_workspace_root("symbols-relative-identity-first");
    let second_root = temp_workspace_root("symbols-relative-identity-second");
    let source = "pub fn shared() {}\n";
    prepare_workspace(
        &first_root,
        &[("src/lib.rs", source), ("src/other.rs", source)],
    )?;
    prepare_workspace(&second_root, &[("src/lib.rs", source)])?;

    let first = extract_symbols_for_paths_with_root(
        &first_root,
        &[
            first_root.join("src/lib.rs"),
            first_root.join("src/other.rs"),
        ],
    );
    let second =
        extract_symbols_for_paths_with_root(&second_root, &[second_root.join("src/lib.rs")]);
    assert!(first.diagnostics.is_empty());
    assert!(second.diagnostics.is_empty());

    let first_lib = first
        .symbols
        .iter()
        .find(|symbol| *symbol.path == first_root.join("src/lib.rs"))
        .expect("first repository lib symbol");
    let first_other = first
        .symbols
        .iter()
        .find(|symbol| *symbol.path == first_root.join("src/other.rs"))
        .expect("first repository other symbol");
    let second_lib = second
        .symbols
        .first()
        .expect("second repository lib symbol");

    assert_ne!(first_lib.path, second_lib.path);
    assert_eq!(
        first_lib.stable_id, second_lib.stable_id,
        "absolute repository roots must not participate in public symbol identity"
    );
    assert_ne!(
        first_lib.stable_id, first_other.stable_id,
        "different repository-relative paths must retain distinct identities"
    );

    cleanup_workspace(&first_root);
    cleanup_workspace(&second_root);
    Ok(())
}

#[test]
fn symbols_rust_php_path_batch_reports_diagnostics_and_continues() -> FriggResult<()> {
    let workspace_root = temp_workspace_root("symbols-rust-php-batch");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/lib.rs", rust_symbols_fixture()),
            ("src/known.php", php_symbols_fixture()),
        ],
    )?;
    let missing_path = workspace_root.join("src/missing.php");
    let paths = vec![
        missing_path.clone(),
        workspace_root.join("src/lib.rs"),
        workspace_root.join("src/known.php"),
    ];

    let output = extract_symbols_for_paths(&paths);

    assert!(
        output.symbols.iter().any(|symbol| {
            *symbol.path == workspace_root.join("src/lib.rs")
                && symbol.kind == SymbolKind::Function
                && symbol.name == "helper"
        }),
        "expected rust symbols from existing file"
    );
    assert!(
        output.symbols.iter().any(|symbol| {
            *symbol.path == workspace_root.join("src/known.php")
                && symbol.kind == SymbolKind::Function
                && symbol.name == "top_level"
        }),
        "expected php symbols from existing file"
    );
    assert_eq!(output.diagnostics.len(), 1);
    assert_eq!(output.diagnostics[0].path, missing_path);
    assert_eq!(output.diagnostics[0].language, Some(SymbolLanguage::Php));

    cleanup_workspace(&workspace_root);
    Ok(())
}
