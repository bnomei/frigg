//! `document_symbols` outlines, nesting limits, and optional follow-up structural queries.

use super::*;

#[tokio::test]
async fn document_symbols_returns_outline_for_supported_files() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return outline")
        .0;

    assert!(
        response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "greeting" && symbol.kind == "function")
    );
    assert!(
        response
            .symbols
            .iter()
            .all(|symbol| symbol.path == "src/lib.rs" && symbol.repository_id == repository_id)
    );
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["source"],
        "tree_sitter"
    );

    let note = response
        .note
        .as_ref()
        .expect("document_symbols should emit metadata note");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("document_symbols note should be valid JSON");
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata"),
        &note_json
    );
    assert_eq!(note_json["source"], "tree_sitter");
    assert_eq!(note_json["heuristic"], false);
}

#[tokio::test]
async fn document_symbols_returns_php_metadata_evidence_counts() {
    let workspace_root = temp_workspace_root("document-symbols-php-evidence");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary php fixture");
    fs::write(
        src_root.join("OrderListener.php"),
        "<?php\n\
         namespace App\\Listeners;\n\
         \n\
         use App\\Attributes\\AsListener;\n\
         use App\\Contracts\\Dispatcher;\n\
         use App\\Exceptions\\OrderException;\n\
         use App\\Handlers\\OrderHandler;\n\
         \n\
         #[AsListener]\n\
         final class OrderListener\n\
         {\n\
             public function __construct(\n\
                 private Dispatcher $dispatcher,\n\
                 private OrderHandler $handler,\n\
             ) {}\n\
         \n\
             #[AsListener]\n\
             public function boot(Dispatcher $dispatcher): void\n\
             {\n\
                 $listener = new OrderHandler();\n\
                 $class = OrderHandler::class;\n\
                 $callable = [OrderHandler::class, 'handle'];\n\
                 dispatch(handler: $listener, options: ['queue' => 'orders']);\n\
         \n\
                 try {\n\
                     $dispatcher->dispatch($listener);\n\
                 } catch (OrderException $exception) {\n\
                     report($exception);\n\
                 }\n\
             }\n\
         }\n",
    )
    .expect("failed to seed temporary php fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/OrderListener.php".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return php outline metadata")
        .0;

    let php_metadata = response
        .metadata
        .as_ref()
        .expect("document_symbols should emit typed metadata")
        .get("php")
        .expect("php metadata summary should be present");
    assert!(
        php_metadata["canonical_name_count"]
            .as_u64()
            .expect("canonical name count should be numeric")
            >= 3
    );
    assert!(
        php_metadata["type_evidence_count"]
            .as_u64()
            .expect("type evidence count should be numeric")
            >= 3
    );
    assert!(
        php_metadata["target_evidence_count"]
            .as_u64()
            .expect("target evidence count should be numeric")
            >= 4
    );
    assert!(
        php_metadata["literal_evidence_count"]
            .as_u64()
            .expect("literal evidence count should be numeric")
            >= 2
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn document_symbols_opt_in_returns_follow_up_structural() {
    let server = server_for_fixture().await;
    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: Some(true),
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return outline with follow-up structural suggestions")
        .0;

    let symbol = response
        .symbols
        .first()
        .expect("fixture outline should contain a top-level symbol");
    assert_eq!(symbol.symbol, "greeting");
    assert!(!symbol.follow_up_structural.is_empty());
    assert_eq!(
        symbol.follow_up_structural[0].params.query,
        "(function_item) @match"
    );
    assert_eq!(
        symbol.follow_up_structural[0].params.path_regex.as_deref(),
        Some("^src/lib\\.rs$")
    );
}

#[tokio::test]
async fn document_symbols_returns_typescript_outline_for_tsx_files() {
    let workspace_root = temp_workspace_root("document-symbols-typescript");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary typescript fixture");
    fs::write(
        src_root.join("App.tsx"),
        "type Props = {};\n\
         export function App(_props: Props) {\n\
             return <Card />;\n\
         }\n",
    )
    .expect("failed to seed temporary typescript fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/App.tsx".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return typescript outline")
        .0;

    assert!(
        response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "Props" && symbol.kind == "type_alias")
    );
    assert!(
        response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "App" && symbol.kind == "function")
    );
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "typescript"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn typescript_constructor_properties_belong_to_their_classes_in_both_outlines() {
    let root = temp_workspace_root("typescript-parameter-properties");
    fs::create_dir_all(root.join("src")).expect("create fixture directory");
    let source = r#"export class Invocation {
  constructor(readonly serverName: string, readonly serverToolName: string) {}
}
export class Tool extends Invocation {
  constructor(
    override readonly serverName: string,
    override serverToolName: string,
    public displayName: string,
    names: readonly string[],
    private client = names,
    protected trust?: boolean,
    isReadOnly?: boolean,
  ) {
    super(serverName, serverToolName);
    function local() {}
  }
  get isReadOnly() { return false; }
}"#;
    let paths = ["src/tools.ts", "src/view.tsx"];
    for path in paths {
        fs::write(root.join(path), source).expect("write TypeScript fixture");
    }
    let server = server_for_workspace_root(&root).await;
    let search = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "server".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("search for both server properties")
        .0;
    assert_eq!(search.matches.len(), 8);
    for path in paths {
        let outline = server
            .document_symbols(Parameters(DocumentSymbolsParams {
                path: path.to_owned(),
                repository_id: Some("repo-001".to_owned()),
                top_level_only: Some(false),
                response_mode: Some(ResponseMode::Full),
                ..Default::default()
            }))
            .await
            .expect("TypeScript outline")
            .0;
        for class in &outline.symbols {
            for name in ["serverName", "serverToolName"] {
                let field = class
                    .children
                    .iter()
                    .find(|item| item.symbol == name)
                    .expect("class property");
                assert_eq!(field.container.as_ref(), Some(&class.symbol));
                assert!(search.matches.iter().any(|hit| hit.path == path
                    && hit.symbol == name
                    && hit.kind == "property"
                    && hit.container == field.container
                    && hit.stable_symbol_id == field.stable_symbol_id
                    && hit.column == Some(field.column)));
            }
        }
        let members = &outline.symbols[1].children;
        assert_eq!(
            members
                .iter()
                .map(|m| (m.symbol.as_str(), m.kind.as_str(), m.line, m.column))
                .collect::<Vec<_>>(),
            [
                ("constructor", "method", 5, 3),
                ("serverName", "property", 6, 23),
                ("serverToolName", "property", 7, 14),
                ("displayName", "property", 8, 12),
                ("client", "property", 10, 13),
                ("trust", "property", 11, 15),
                ("isReadOnly", "method", 17, 3),
            ]
        );
        let locals = &members[0].children;
        assert_eq!(locals.len(), 1);
        assert_eq!(locals[0].symbol, "local");
    }
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn python_constructor_fields_belong_to_their_classes_in_both_outlines() {
    let root = temp_workspace_root("python-constructor-fields");
    fs::create_dir_all(root.join("src")).expect("create fixture directory");
    let source = r#"class TextSplitter:
    _chunk_mode: str
    def __init__(self, other):
        self._chunk_size = 10
        self._chunk_overlap: int = 2
        self._chunk_size = 20
        self._chunk_mode = 'text'
        self._chunk_limit = 30
        _chunk_local = self._chunk_read
        other._chunk_other = self.part._chunk_read
        self.part._chunk_nested = 1
        def helper():
            self._chunk_helper = 1
    _chunk_limit = 0
    def reset(self):
        self._chunk_reset = 0
class Alternate:
    def configure(self):
        self._chunk_size = 0
        self._chunk_total = 2
    @final
    def __init__(this: Self):
        this._chunk_size = 5
        this.configure()
class Static:
    @builtins.staticmethod
    def __init__(self):
        self._chunk_static = 1
class Factory:
    @classmethod
    def __init__(cls):
        cls._chunk_class = 1
def __init__(self):
    self._chunk_module = 1
"#;
    fs::write(root.join("src/base.py"), source).expect("write Python fixture");
    let server = server_for_workspace_root(&root).await;
    let search = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "_chunk_".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("search for Python fields")
        .0;
    let outline = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/base.py".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            top_level_only: Some(false),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("Python outline")
        .0;
    let expected = [
        ("TextSplitter", "_chunk_mode", "property", 2, 5),
        ("TextSplitter", "_chunk_size", "field", 4, 14),
        ("TextSplitter", "_chunk_overlap", "field", 5, 14),
        ("TextSplitter", "_chunk_limit", "property", 14, 5),
        ("TextSplitter", "_chunk_reset", "field", 16, 14),
        ("Alternate", "_chunk_total", "field", 20, 14),
        ("Alternate", "_chunk_size", "field", 23, 14),
    ];
    assert_eq!(search.matches.len(), expected.len());
    for (owner, name, kind, line, column) in expected {
        let member = outline
            .symbols
            .iter()
            .find(|class| class.symbol == owner)
            .and_then(|class| class.children.iter().find(|item| item.symbol == name))
            .expect("direct class member");
        assert_eq!(member.container.as_deref(), Some(owner));
        assert_eq!(
            (member.kind.as_str(), member.line, member.column),
            (kind, line, column)
        );
        if kind == "field" {
            assert_eq!(member.end_column, Some(column + name.len()));
        }
        assert!(search.matches.iter().any(|hit| hit.symbol == name
            && hit.kind == kind
            && hit.container == member.container
            && hit.stable_symbol_id == member.stable_symbol_id
            && hit.line == line
            && hit.column == Some(column)));
    }
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn document_symbols_returns_python_outline() {
    let workspace_root = temp_workspace_root("document-symbols-python");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary python fixture");
    fs::write(
        src_root.join("app.py"),
        concat!(
            "type Alias = str\n",
            "class Service:\n",
            "    def run(self) -> None:\n",
            "        pass\n",
            "\n",
            "def helper() -> Alias:\n",
            "    return \"ok\"\n",
        ),
    )
    .expect("failed to seed temporary python fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/app.py".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return python outline")
        .0;

    assert!(
        response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "Alias" && symbol.kind == "type_alias")
    );
    assert!(
        response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "Service" && symbol.kind == "class")
    );
    assert!(
        response
            .symbols
            .iter()
            .flat_map(|symbol| symbol.children.iter())
            .any(|symbol| symbol.symbol == "run" && symbol.kind == "method")
    );
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "python"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn document_symbols_nests_python_methods_in_stub_and_function_local_classes() {
    let workspace_root = temp_workspace_root("document-symbols-python-classes");
    fs::create_dir_all(&workspace_root).expect("failed to create Python workspace");
    fs::write(
        workspace_root.join("api.pyi"),
        concat!(
            "class Api:\n",
            "    class Execution:\n",
            "        def set_progress(self, value: float) -> None: ...\n",
        ),
    )
    .expect("failed to write stub");
    fs::write(
        workspace_root.join("test_inputs.py"),
        concat!(
            "@pytest.mark.asyncio\n",
            "async def test_inputs():\n",
            "    class Consumer:\n",
            "        @classmethod\n",
            "        def check_lazy_status(cls, rows):\n",
            "            return []\n",
        ),
    )
    .expect("failed to write Python test");
    let server = server_for_workspace_root(&workspace_root).await;

    for (path, root, class, method, line) in [
        ("api.pyi", "Api", "Execution", "set_progress", 3),
        (
            "test_inputs.py",
            "test_inputs",
            "Consumer",
            "check_lazy_status",
            5,
        ),
    ] {
        let response = server
            .document_symbols(Parameters(DocumentSymbolsParams {
                path: path.to_owned(),
                repository_id: Some("repo-001".to_owned()),
                response_mode: Some(ResponseMode::Full),
                top_level_only: Some(false),
                ..Default::default()
            }))
            .await
            .expect("Python outline should resolve")
            .0;
        assert_eq!(response.symbols.len(), 1);
        let outer = &response.symbols[0];
        assert_eq!(outer.symbol, root);
        let inner = &outer.children[0];
        assert_eq!(inner.symbol, class);
        assert_eq!(inner.kind, "class");
        assert_eq!(inner.container.as_deref(), Some(root));
        let member = &inner.children[0];
        assert_eq!(member.symbol, method);
        assert_eq!(member.kind, "method");
        assert_eq!(member.container.as_deref(), Some(class));
        assert_eq!(member.line, line);
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn document_symbols_returns_additional_baseline_language_outlines() {
    let workspace_root = temp_workspace_root("document-symbols-additional-baselines");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary baseline fixtures");
    fs::write(
        src_root.join("main.go"),
        concat!(
            "package main\n",
            "type Service struct{}\n",
            "func helper() string { return \"ok\" }\n",
        ),
    )
    .expect("failed to seed temporary go fixture");
    fs::write(
        src_root.join("App.kt"),
        concat!(
            "class Service {\n",
            "    fun run(): String = \"ok\"\n",
            "}\n",
            "typealias Alias = String\n",
        ),
    )
    .expect("failed to seed temporary kotlin fixture");
    fs::write(
        src_root.join("Main.java"),
        concat!(
            "class JavaService {\n",
            "    String run() { return \"ok\"; }\n",
            "}\n",
        ),
    )
    .expect("failed to seed temporary java fixture");
    fs::write(
        src_root.join("init.lua"),
        concat!("function Service.run()\n", "    return \"ok\"\n", "end\n",),
    )
    .expect("failed to seed temporary lua fixture");
    fs::write(
        src_root.join("main.roc"),
        concat!("UserId := U64\n", "greet = |name| name\n",),
    )
    .expect("failed to seed temporary roc fixture");
    fs::write(
        src_root.join("main.nim"),
        concat!(
            "type Service = object\n",
            "proc helper(): string =\n",
            "  \"ok\"\n",
        ),
    )
    .expect("failed to seed temporary nim fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let go_response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/main.go".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return go outline")
        .0;
    assert!(
        go_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "main" && symbol.kind == "module")
    );
    assert_eq!(
        go_response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "go"
    );

    let kotlin_response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/App.kt".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return kotlin outline")
        .0;
    assert!(
        kotlin_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "Service" && symbol.kind == "class")
    );
    assert!(
        kotlin_response
            .symbols
            .iter()
            .flat_map(|symbol| symbol.children.iter())
            .any(|symbol| symbol.symbol == "run" && symbol.kind == "method")
    );
    assert_eq!(
        kotlin_response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "kotlin"
    );

    let java_response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/Main.java".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return java outline")
        .0;
    assert!(
        java_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "JavaService" && symbol.kind == "class")
    );
    assert!(
        java_response
            .symbols
            .iter()
            .flat_map(|symbol| symbol.children.iter())
            .any(|symbol| symbol.symbol == "run" && symbol.kind == "method")
    );
    assert_eq!(
        java_response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "java"
    );

    let lua_response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/init.lua".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return lua outline")
        .0;
    assert!(
        lua_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "run" && symbol.kind == "function")
    );
    assert_eq!(
        lua_response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "lua"
    );

    let roc_response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/main.roc".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return roc outline")
        .0;
    assert!(
        roc_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "UserId" && symbol.kind == "type_alias")
    );
    assert!(
        roc_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "greet" && symbol.kind == "function")
    );
    assert_eq!(
        roc_response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "roc"
    );

    let nim_response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/main.nim".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return nim outline")
        .0;
    assert!(
        nim_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "Service" && symbol.kind == "struct")
    );
    assert!(
        nim_response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "helper" && symbol.kind == "function")
    );
    assert_eq!(
        nim_response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["language"],
        "nim"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn nim_enum_cases_share_targets_between_search_and_nested_outlines() {
    let root = temp_workspace_root("nim-enum-cases");
    let path = "src/messageenums.nim";
    fs::create_dir_all(root.join("src")).expect("create fixture directory");
    fs::write(
        root.join(path),
        concat!(
            "type\n",
            "  ErrorCode* {.pure.} = enum\n",
            "    RequestCancelled = -32800 # NotACase\n",
            "    ServerNotInitialized = -32002\n",
            "discard ErrorCode.ServerNotInitialized\n",
        ),
    )
    .expect("write Nim fixture");
    let server = server_for_workspace_root(&root).await;
    let outline = |top_level_only| {
        server.document_symbols(Parameters(DocumentSymbolsParams {
            path: path.to_owned(),
            repository_id: Some("repo-001".to_owned()),
            top_level_only: Some(top_level_only),
            ..Default::default()
        }))
    };
    let top = outline(true).await.expect("top-level outline").0;
    assert_eq!(top.symbols.len(), 1);
    assert_eq!(top.symbols[0].symbol, "ErrorCode");
    assert!(top.symbols[0].children.is_empty());

    let nested = outline(false).await.expect("nested outline").0;
    assert_eq!(nested.symbols.len(), 1);
    let owner = &nested.symbols[0];
    assert_eq!(owner.kind, "enum");
    let cases = [("RequestCancelled", 3), ("ServerNotInitialized", 4)];
    assert_eq!(owner.children.len(), cases.len());
    let batch = server
        .search_batch(Parameters(
            serde_json::from_value(serde_json::json!({
                "probes": [
                    {"id":"text", "kind":"text", "query":"RequestCancelled"},
                    {"id":"case", "kind":"symbol", "query":"ErrorCode.RequestCancelled"},
                    {"id":"other", "kind":"symbol", "query":"Other.RequestCancelled"}
                ]
            }))
            .expect("enum probes"),
        ))
        .await
        .expect("search for qualified enum member")
        .0;
    assert_eq!(batch.matches.len(), 1);
    assert_eq!(batch.matches[0].probe_ids, ["text", "case"]);
    assert_eq!(batch.matches[0].container.as_deref(), Some("ErrorCode"));
    assert_eq!(
        batch.matches[0].stable_symbol_id,
        owner.children[0].stable_symbol_id
    );
    for (case, (name, line)) in owner.children.iter().zip(cases) {
        assert_eq!(case.symbol, name);
        assert_eq!(case.kind, "enum_case");
        assert_eq!(case.container.as_deref(), Some("ErrorCode"));
        assert_eq!((case.line, case.column), (line, 5));
        let search = server
            .search_symbol(Parameters(SearchSymbolParams {
                query: name.to_owned(),
                repository_id: Some(owner.repository_id.clone()),
                ..Default::default()
            }))
            .await
            .expect("search for enum member")
            .0;
        assert_eq!(search.matches.len(), 1);
        let hit = &search.matches[0];
        assert_eq!(hit.symbol, name);
        assert_eq!((hit.line, hit.column), (line, Some(5)));
        assert_eq!(hit.kind, case.kind);
        assert_eq!(hit.container, case.container);
        assert!(case.stable_symbol_id.is_some());
        assert_eq!(hit.stable_symbol_id, case.stable_symbol_id);
        for target in [&case.target_ref, &hit.target_ref] {
            let replay = server
                .go_to_definition(Parameters(GoToDefinitionParams {
                    target: Some(target.clone().expect("enum member target")),
                    ..Default::default()
                }))
                .await
                .expect("resolve enum member target")
                .0;
            assert_eq!(replay.matches.len(), 1);
            assert_eq!(replay.matches[0].stable_symbol_id, case.stable_symbol_id);
        }
    }
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn nim_field_search_matches_each_owner_and_conditional_outline() {
    let root = temp_workspace_root("nim-fields");
    let path = "src/fields.nim";
    fs::create_dir_all(root.join("src")).expect("create fixture directory");
    fs::write(
        root.join(path),
        r#"type
  MFile* = object
    fd*, mslc*: int
    when defined(windows):
      fh*: int
  Other = object
    mslc: string
when not haveStatx:
  type Statx* {.final, pure.} = object
    stx_dev_major*: uint32
else:
  type Statx* {.importc: "struct statx".} = object
    stx_dev_major*: uint32
"#,
    )
    .expect("write Nim fields");
    let server = server_for_workspace_root(&root).await;
    let outline = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: path.to_owned(),
            repository_id: Some("repo-001".to_owned()),
            top_level_only: Some(false),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("nested Nim outline")
        .0;
    assert_eq!(
        outline
            .symbols
            .iter()
            .map(|owner| (owner.symbol.as_str(), owner.children.len()))
            .collect::<Vec<_>>(),
        [("MFile", 3), ("Other", 1), ("Statx", 1), ("Statx", 1)]
    );
    let mut members = Vec::new();
    for owner in &outline.symbols {
        for field in &owner.children {
            assert_eq!(field.container.as_ref(), Some(&owner.symbol));
            assert_eq!(field.kind, "field");
            assert_eq!(field.end_column, Some(field.column + field.symbol.len()));
            assert!(field.stable_symbol_id.is_some());
            members.push(field);
        }
    }
    assert_eq!(
        members
            .iter()
            .map(|f| (f.symbol.as_str(), f.line, f.column))
            .collect::<Vec<_>>(),
        [
            ("fd", 3, 5),
            ("mslc", 3, 10),
            ("fh", 5, 7),
            ("mslc", 7, 5),
            ("stx_dev_major", 10, 5),
            ("stx_dev_major", 13, 5),
        ]
    );
    assert_ne!(members[4].stable_symbol_id, members[5].stable_symbol_id);
    for (query, expected) in [
        ("mslc", vec![members[1], members[3]]),
        ("MFile.mslc", vec![members[1]]),
        ("MFile.fh", vec![members[2]]),
        ("Statx.stx_dev_major", vec![members[4], members[5]]),
    ] {
        let result = server
            .search_symbol(Parameters(SearchSymbolParams {
                query: query.to_owned(),
                repository_id: Some("repo-001".to_owned()),
                response_mode: Some(ResponseMode::Full),
                ..Default::default()
            }))
            .await
            .expect("search for Nim field")
            .0;
        assert_eq!(result.matches.len(), expected.len(), "{query}");
        for (hit, field) in result.matches.iter().zip(expected) {
            assert_eq!(hit.symbol, field.symbol);
            assert_eq!(hit.kind, field.kind);
            assert_eq!(hit.container, field.container);
            assert_eq!((hit.line, hit.column), (field.line, Some(field.column)));
            assert_eq!(hit.stable_symbol_id, field.stable_symbol_id);
        }
    }
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn document_symbols_returns_hierarchy_for_nested_symbols() {
    let workspace_root = temp_workspace_root("document-symbols-hierarchy");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "mod inner {\n    pub fn nested() {}\n}\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return nested outline")
        .0;

    assert_eq!(response.symbols.len(), 1);
    assert_eq!(response.symbols[0].symbol, "inner");
    assert_eq!(response.symbols[0].children.len(), 1);
    assert_eq!(response.symbols[0].children[0].symbol, "nested");
    assert_eq!(
        response.symbols[0].children[0].container.as_deref(),
        Some("inner")
    );
    for symbol in [&response.symbols[0], &response.symbols[0].children[0]] {
        let match_id = symbol
            .match_id
            .as_deref()
            .expect("every recursive symbol should be bound to the result handle");
        assert!(
            matches!(
                symbol.target_ref.as_ref(),
                Some(frigg::mcp::types::TargetRef::ResultMatch {
                    result_handle,
                    match_id: target_match_id,
                    ..
                }) if response.result_handle.as_deref() == Some(result_handle)
                    && target_match_id == match_id
            ),
            "every recursive symbol should publish its bound target_ref"
        );
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn document_symbols_lists_deeply_nested_symbols_under_the_last_outline_level() {
    let workspace_root = temp_workspace_root("document-symbols-deep");
    fs::create_dir_all(&workspace_root).expect("failed to create temporary fixture");
    let nested = (0..3_000)
        .map(|level| format!("function f{level}() {{\n"))
        .collect::<String>();
    fs::write(
        workspace_root.join("deep.ts"),
        nested + &"}\n".repeat(3_000),
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "deep.ts".to_owned(),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return the nested outline")
        .0;

    let mut outline = &response.symbols;
    for level in 0..49 {
        assert_eq!(outline.len(), 1);
        assert_eq!(outline[0].symbol, format!("f{level}"));
        outline = &outline[0].children;
    }
    assert_eq!(outline.len(), 2_951);
    let last = &outline[2_950];
    assert_eq!(last.symbol, "f2999");
    // The depth cap flattens the outline, not the lexical parent recorded in `container`.
    assert_eq!(last.container.as_deref(), Some("f2998"));
    assert!(outline.iter().all(|symbol| symbol.children.is_empty()));

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn document_symbols_top_level_only_defaults_to_compact_and_clears_children() {
    let workspace_root = temp_workspace_root("document-symbols-top-level-only");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "mod inner {\n    pub fn nested() {}\n}\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            top_level_only: None,
            ..Default::default()
        }))
        .await
        .expect("compact document_symbols should return a top-level outline")
        .0;

    assert_eq!(response.symbols.len(), 1);
    assert_eq!(response.symbols[0].symbol, "inner");
    assert!(
        response.top_level_only,
        "top_level_only should default true"
    );
    assert_eq!(response.total_symbols, 1);
    assert_eq!(response.returned, 1);
    assert!(!response.truncated);
    assert!(
        response.symbols[0].children.is_empty(),
        "top_level_only should suppress child symbol trees"
    );
    assert!(response.metadata.is_none());
    assert!(response.note.is_none());
    assert!(
        response.result_handle.is_some(),
        "compact document_symbols should return a result handle"
    );
    assert!(
        response.symbols[0].match_id.is_some(),
        "compact document_symbols should expose match ids"
    );
    assert!(
        response.symbols[0].target_ref.is_some(),
        "compact document_symbols should expose a target_ref with each match id"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn document_symbols_pagination_is_honest_about_truncation() {
    let workspace_root = temp_workspace_root("document-symbols-pagination");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    let mut source = String::new();
    for index in 0..6 {
        source.push_str(&format!("pub fn item_{index}() {{}}\n"));
    }
    fs::write(src_root.join("lib.rs"), source).expect("failed to seed fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let first = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            limit: Some(2),
            resume_from: None,
            continuation: None,
            top_level_only: Some(true),
            ..Default::default()
        }))
        .await
        .expect("first page should succeed")
        .0;

    assert_eq!(first.total_symbols, 6);
    assert_eq!(first.returned, 2);
    assert!(first.truncated, "first page must report truncated=true");
    assert_eq!(first.resume_from, Some(2));
    assert_eq!(first.symbols.len(), 2);
    assert_eq!(first.symbols[0].symbol, "item_0");
    assert_eq!(first.symbols[1].symbol, "item_1");
    assert_eq!(first.completeness.total, Some(6));
    assert!(first.completeness.truncated);

    let v2_second = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            limit: Some(2),
            resume_from: None,
            continuation: first.completeness.continuation.clone(),
            top_level_only: Some(true),
            ..Default::default()
        }))
        .await
        .expect("v2 continuation page should succeed")
        .0;
    assert_eq!(v2_second.symbols[0].symbol, "item_2");
    assert_eq!(v2_second.symbols[1].symbol, "item_3");

    let second = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            limit: Some(2),
            resume_from: first.resume_from,
            continuation: None,
            top_level_only: Some(true),
            ..Default::default()
        }))
        .await
        .expect("second page should succeed")
        .0;

    assert_eq!(second.total_symbols, 6);
    assert_eq!(second.returned, 2);
    assert!(second.truncated);
    assert_eq!(second.resume_from, Some(4));
    assert_eq!(second.symbols[0].symbol, "item_2");
    assert_eq!(second.symbols[1].symbol, "item_3");

    let last = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            limit: Some(2),
            resume_from: second.resume_from,
            continuation: None,
            top_level_only: Some(true),
            ..Default::default()
        }))
        .await
        .expect("last page should succeed")
        .0;

    assert_eq!(last.total_symbols, 6);
    assert_eq!(last.returned, 2);
    assert!(!last.truncated, "final page must not claim truncation");
    assert!(last.resume_from.is_none());
    assert_eq!(last.symbols[0].symbol, "item_4");
    assert_eq!(last.symbols[1].symbol, "item_5");

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn document_symbols_returns_blade_outline() {
    let workspace_root = temp_workspace_root("document-symbols-blade");
    let blade_root = workspace_root.join("resources/views/components/dashboard");
    fs::create_dir_all(&blade_root).expect("failed to create temporary blade fixture");
    fs::write(
        blade_root.join("panel.blade.php"),
        "@section('hero')\n\
         @props(['title' => 'Dashboard'])\n\
         @aware(['tone'])\n\
         <x-slot:icon />\n\
         <x-alert.banner />\n\
         <livewire:orders.table />\n\
         <flux:button wire:click=\"save\" wire:model.live=\"state\" />\n",
    )
    .expect("failed to seed temporary blade fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "resources/views/components/dashboard/panel.blade.php".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
        .expect("document_symbols should return blade outline")
        .0;

    assert!(
        response
            .symbols
            .iter()
            .any(|symbol| symbol.symbol == "components.dashboard.panel" && symbol.kind == "module")
    );
    assert!(
        response
            .symbols
            .iter()
            .flat_map(|symbol| symbol.children.iter())
            .any(|symbol| symbol.symbol == "dashboard.panel" && symbol.kind == "component")
    );
    assert!(
        response
            .symbols
            .iter()
            .flat_map(|symbol| symbol.children.iter())
            .any(|symbol| symbol.symbol == "hero" && symbol.kind == "section")
    );
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("document_symbols should emit typed metadata")["source"],
        "tree_sitter"
    );
    let blade_metadata = response
        .metadata
        .as_ref()
        .expect("document_symbols should emit typed metadata")
        .get("blade")
        .expect("blade metadata summary should be present");
    assert_eq!(blade_metadata["relations_detected"], 1);
    assert_eq!(
        blade_metadata["livewire_components"],
        serde_json::json!(["orders.table"])
    );
    assert_eq!(
        blade_metadata["wire_directives"],
        serde_json::json!(["wire:click", "wire:model.live"])
    );
    assert_eq!(
        blade_metadata["flux_components"],
        serde_json::json!(["flux:button"])
    );
    assert_eq!(blade_metadata["flux_registry_version"], "2026-03-08-mvp");

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn blade_slots_belong_to_their_matched_component_in_both_outlines() {
    let root = temp_workspace_root("blade-component-owners");
    fs::create_dir_all(root.join("resources/views")).expect("create views");
    let path = "resources/views/filters.blade.php";
    fs::write(
        root.join(path),
        r#"<x-shop::drawer
    :open="$a > $b" label='/>'
>
  <x-shop::drawer />
  <x-shop::drawer>
    <x-slot:header></x-slot>
  </x-shop::drawer>
  <div title="</x-shop::drawer>"></div>
  <x-slot:header></x-slot>
</x-shop::drawer>
<x-shop::drawer>
  <x-slot:header></x-slot>
</x-shop::drawer>
<script type="text/x-template">
<x-shop::accordion>
  <x-slot:header></x-slot>
</x-shop::accordion>
</script>
<x-broken>
<x-slot:outside />
</x-broken"#,
    )
    .expect("write Blade fixture");
    let server = server_for_workspace_root(&root).await;
    let outline = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: path.to_owned(),
            top_level_only: Some(false),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("Blade outline")
        .0;
    let search = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "header".to_owned(),
            path_class: Some(SearchSymbolPathClass::Any),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("indexed Blade slots")
        .0;

    let top = &outline.symbols[0].children;
    assert_eq!(
        top.iter()
            .map(|s| (s.symbol.as_str(), s.line))
            .collect::<Vec<_>>(),
        [
            ("shop::drawer", 1),
            ("shop::drawer", 11),
            ("shop::accordion", 15),
            ("broken", 19),
            ("outside", 20),
        ]
    );
    let outer = &top[0];
    assert_eq!(
        (outer.column, outer.end_line, outer.end_column),
        (2, Some(1), Some(16))
    );
    assert!(outer.children[0].children.is_empty());
    let inner = &outer.children[1];
    assert_eq!(
        (inner.line, inner.container.as_deref()),
        (5, Some("shop::drawer"))
    );
    assert_eq!(search.matches.len(), 4);
    for (owner, line, column) in [
        (inner, 6, 6),
        (outer, 9, 4),
        (&top[1], 12, 4),
        (&top[2], 16, 4),
    ] {
        let slot = owner
            .children
            .iter()
            .find(|s| s.symbol == "header")
            .expect("direct header slot");
        assert_eq!((slot.line, slot.column), (line, column));
        assert_eq!(slot.container.as_ref(), Some(&owner.symbol));
        assert!(slot.target_ref.is_some() && slot.stable_symbol_id.is_some());
        assert!(search.matches.iter().any(|hit| hit.line == line
            && hit.column == Some(column)
            && hit.container == slot.container
            && hit.stable_symbol_id == slot.stable_symbol_id));
    }
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn document_symbols_rejects_unsupported_extension_with_typed_error() {
    let server = server_for_fixture().await;
    let error = match server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "README.md".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
    {
        Ok(_) => panic!("unsupported document_symbols extension should be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error_data_field(&error, "supported_extensions"),
        &serde_json::json!([
            ".rs",
            ".php",
            ".blade.php",
            ".ts",
            ".tsx",
            ".mts",
            ".cts",
            ".py",
            ".pyi",
            ".go",
            ".kt",
            ".kts",
            ".java",
            ".lua",
            ".roc",
            ".nim",
            ".nims",
            ".blood",
            ".goose",
            ".rt"
        ])
    );
}

#[tokio::test]
async fn document_symbols_rejects_over_budget_source_with_typed_error() {
    let workspace_root = temp_workspace_root("document-symbols-max-bytes");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(src_root.join("lib.rs"), "pub fn oversized_symbol() {}\n")
        .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root_with_max_file_bytes(&workspace_root, 8).await;

    let error = match server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            include_follow_up_structural: None,
            response_mode: Some(ResponseMode::Full),
            top_level_only: Some(false),
            ..Default::default()
        }))
        .await
    {
        Ok(_) => panic!("over-budget document_symbols request should be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));

    let data = error
        .data
        .as_ref()
        .expect("document_symbols over-budget error should carry structured data");
    assert_eq!(data["path"], "src/lib.rs");
    assert_eq!(data["max_bytes"], 8);
    assert!(
        data["bytes"]
            .as_u64()
            .expect("document_symbols bytes should be numeric")
            > 8
    );

    cleanup_workspace_root(&workspace_root);
}
