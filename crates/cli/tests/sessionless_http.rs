#![allow(clippy::panic)]

//! Repository sharing, handle lifetimes, and idle cleanup across sessionless MCP 2026-07-28 requests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use frigg::embeddings::http_client_builder;
use frigg::mcp::{FriggMcpServer, RuntimeTaskRegistry};
use frigg::searcher::ValidatedManifestCandidateCache;
use frigg::settings::{FriggConfig, RuntimeProfile, RuntimeTransportKind};
use frigg::watch::{WatchRuntime, maybe_start_watch_runtime};
use reqwest::{Client, StatusCode};
use rmcp::transport::StreamableHttpServerConfig;
use serde_json::{Value, json};

const VERSION: &str = "2026-07-28";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        // Without configured roots, the server authorizes paths under its current Git root.
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("sessionless-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).expect("create fixture directory");
        Self {
            root: root.canonicalize().expect("resolve fixture directory"),
        }
    }

    /// A function named after the repository makes cross-repository hits identifiable.
    fn repository(&self, name: &str) -> PathBuf {
        let root = self.root.join(name);
        std::fs::create_dir_all(root.join(".git")).expect("create repository");
        write(&root, "src/lib.rs", &format!("pub fn {name}() {{}}\n"));
        root
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().expect("file has a directory"))
        .expect("create source directory");
    std::fs::write(path, text).expect("write source file");
}

struct Server {
    url: String,
    client: Client,
    frigg: FriggMcpServer,
    watch: Arc<WatchRuntime>,
    serving: tokio::task::JoinHandle<()>,
}

impl Server {
    async fn start(workspace_roots: &[&Path]) -> Self {
        let roots = workspace_roots.iter().map(|root| root.to_path_buf());
        let config = FriggConfig::from_optional_workspace_roots(roots.collect())
            .expect("workspace roots are valid");
        let tasks = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
        let manifests = Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        let frigg = FriggMcpServer::new_with_runtime(
            config.clone(),
            RuntimeProfile::HttpLoopbackService,
            true,
            Arc::clone(&tasks),
            Arc::clone(&manifests),
        );
        let watch = maybe_start_watch_runtime(
            &config,
            RuntimeTransportKind::LoopbackHttp,
            tasks,
            manifests,
            Some(frigg.repository_cache_invalidation_callback()),
        )
        .expect("start watcher")
        .map(Arc::new)
        .expect("watcher is on for HTTP");
        frigg.set_watch_runtime(Some(Arc::clone(&watch)));

        let mut http_config = StreamableHttpServerConfig::default();
        http_config.legacy_session_mode = true;
        let service = frigg.clone().streamable_http_service(http_config);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback port");
        let url = format!("http://{}/mcp", listener.local_addr().expect("address"));
        let router = axum::Router::new().nest_service("/mcp", service);
        let serving = tokio::spawn(async move {
            axum::serve(listener, router).await.expect("serve HTTP");
        });
        Self {
            url,
            client: http_client_builder()
                .no_proxy()
                .timeout(Duration::from_secs(60))
                .build()
                .expect("build HTTP client"),
            frigg,
            watch,
            serving,
        }
    }

    fn request(&self, method: &str, mut params: Value) -> reqwest::RequestBuilder {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}
        });
        let mut request = self
            .client
            .post(&self.url)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", VERSION)
            .header("mcp-method", method);
        if let Some(name) = params.get("name").or(params.get("uri")) {
            request = request.header("mcp-name", name.as_str().expect("name is text"));
        }
        request.json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
    }

    async fn send(&self, method: &str, params: Value) -> Result<Value, Value> {
        let response = self
            .request(method, params)
            .send()
            .await
            .expect("send request");
        assert!(!response.headers().contains_key("mcp-session-id"));
        let body = response.text().await.expect("read response");
        let message = body
            .lines()
            .map(|line| line.strip_prefix("data: ").unwrap_or(line))
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|message| message.get("id").is_some())
            .unwrap_or_else(|| panic!("no answer in {body:?}"));
        match message.get("error") {
            Some(error) => Err(error.clone()),
            None => Ok(message["result"].clone()),
        }
    }

    async fn call(&self, tool: &str, arguments: Value) -> Result<Value, Value> {
        let params = json!({"name": tool, "arguments": arguments});
        let result = self.send("tools/call", params).await?;
        assert_ne!(result["isError"], true, "{result}");
        Ok(match result.get("structuredContent") {
            Some(content) => content.clone(),
            None => result["content"][0]["text"].clone(),
        })
    }

    async fn open(&self, root: &Path) -> Value {
        self.call("workspace", json!({"path": root}))
            .await
            .expect("open repository")
    }

    async fn search(&self, arguments: Value) -> Result<Vec<String>, Value> {
        let found = self.call("search_text", arguments).await?;
        let rows = found["matches"].as_array().expect("search returns rows");
        Ok(rows.iter().map(|row| text(&row["path"])).collect())
    }

    fn is_watching(&self) -> bool {
        self.frigg.service_status_snapshot().repositories[0]
            .watch
            .active
    }

    async fn wait_until_released(&self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.is_watching() {
            assert!(Instant::now() < deadline, "watcher was not released");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.serving.abort();
        self.frigg.set_watch_runtime(None);
        assert!(Arc::strong_count(&self.watch) > 0);
    }
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{value} is not text"))
        .to_owned()
}

fn repository_id(opened: &Value) -> String {
    text(&opened["repository"]["repository_id"])
}

fn message(error: &Value) -> String {
    text(&error["message"])
}

fn first_match(found: &Value) -> Value {
    json!({
        "result_handle": found["result_handle"],
        "match_id": found["matches"][0]["match_id"],
    })
}

#[tokio::test]
async fn discovery_and_lists_name_the_version_and_how_long_they_last() {
    let server = Server::start(&[]).await;

    let discovered = server
        .send("server/discover", json!({}))
        .await
        .expect("discover");
    let versions = discovered["supportedVersions"]
        .as_array()
        .expect("versions");
    assert!(versions.contains(&json!(VERSION)), "{versions:?}");
    assert!(versions.contains(&json!("2025-11-25")), "{versions:?}");

    let tools = server.send("tools/list", json!({})).await.expect("tools");
    let resources = server
        .send("resources/list", json!({}))
        .await
        .expect("resources");
    let prompts = server
        .send("prompts/list", json!({}))
        .await
        .expect("prompts");
    let uri = &resources["resources"][0]["uri"];
    let resource = server
        .send("resources/read", json!({ "uri": uri }))
        .await
        .expect("resource");
    let skills = server.send("skills/list", json!({})).await.expect("skills");
    let skill_uri = json!({"uri": skills["skills"][0]["uri"]});
    let skill = server
        .send("skills/get", skill_uri.clone())
        .await
        .expect("skill");
    let skill_md = server
        .send("resources/read", skill_uri)
        .await
        .expect("SKILL.md");
    for result in [
        &discovered,
        &tools,
        &resources,
        &prompts,
        &resource,
        &skills,
        &skill,
        &skill_md,
    ] {
        assert!(result["ttlMs"].as_u64() > Some(0), "{result}");
        assert_eq!(result["cacheScope"], "public", "{result}");
        assert_eq!(result["resultType"], "complete", "{result}");
    }
    let again = server.send("tools/list", json!({})).await.expect("tools");
    assert_eq!(tools["tools"], again["tools"]);

    let extensions = &discovered["capabilities"]["extensions"];
    assert_eq!(extensions["io.modelcontextprotocol/skills"], json!({}));

    for (method, uri) in [
        ("resources/read", "frigg://policy/missing.json"),
        ("resources/read", "skill://frigg-first-code-search/mcp.json"),
        ("skills/get", "skill://missing/SKILL.md"),
    ] {
        let error = server
            .send(method, json!({ "uri": uri }))
            .await
            .expect_err("does not exist");
        assert_eq!(error["code"], -32602, "{uri}: {error}");
    }
}

#[tokio::test]
async fn a_call_uses_the_only_open_repository_and_never_guesses_among_several() {
    let fixture = Fixture::new();
    let (first, second) = (fixture.repository("first"), fixture.repository("second"));
    let server = Server::start(&[]).await;

    let first_id = repository_id(&server.open(&first).await);
    let found = server.search(json!({"query": "pub fn"})).await;
    assert_eq!(found, Ok(vec!["src/lib.rs".to_owned()]));

    // Opening a second repository makes unscoped requests ambiguous for all clients.
    let second_id = repository_id(&server.open(&second).await);
    let error = server
        .search(json!({"query": "pub fn"}))
        .await
        .expect_err("several repositories are open");
    assert_eq!(error["code"], -32602, "{error}");
    for name in [&first_id, &second_id] {
        assert!(message(&error).contains(name), "{error}");
    }
    let listed = error["data"]["open_repositories"].as_array().expect("list");
    assert_eq!(listed.len(), 2, "{error}");

    let status = server.call("workspace", json!({})).await.expect("status");
    assert_eq!(status["repository"], Value::Null);
    assert_eq!(
        &status["open_repositories"],
        &error["data"]["open_repositories"]
    );
    assert_eq!(status["open_repository_total"], 2);

    for (id, name) in [(&first_id, "first"), (&second_id, "second")] {
        let query = json!({"query": "pub fn", "repository_id": id});
        let found = server.call("search_text", query).await.expect("search");
        assert_eq!(
            found["matches"][0]["excerpt"],
            format!("pub fn {name}() {{}}")
        );
    }
}

#[tokio::test]
async fn only_the_first_of_many_open_repositories_are_listed() {
    let fixture = Fixture::new();
    let server = Server::start(&[]).await;
    let mut last = Value::Null;
    for number in 0..12 {
        let root = fixture.repository(&format!("worktree{number:02}"));
        last = server.open(&root).await;
    }
    assert_eq!(last["repository"]["display_name"], "worktree11", "{last}");

    let error = server
        .search(json!({"query": "pub fn"}))
        .await
        .expect_err("several repositories are open");
    assert!(message(&error).contains("and 2 more"), "{error}");
    for listing in [&last, &error["data"]] {
        let listed = listing["open_repositories"].as_array().expect("list");
        assert_eq!(listed.len(), 10, "{listing}");
        assert_eq!(listing["open_repository_total"], 12, "{listing}");
    }
}

#[tokio::test]
async fn proposed_calls_work_while_several_repositories_are_open() {
    let fixture = Fixture::new();
    let (first, second) = (fixture.repository("first"), fixture.repository("second"));
    // Two definitions on one line trigger a document-symbols suggestion.
    write(&first, "src/two.rs", "pub fn one() {} pub fn two() {}\n");
    let server = Server::start(&[]).await;
    let id = repository_id(&server.open(&first).await);
    let other_id = repository_id(&server.open(&second).await);
    let probe = |id: &str, kind, query| json!({"id": format!("{id}-{query}"), "kind": kind, "query": query, "repository_id": id});

    let mut proposed = Vec::new();
    for (tool, arguments) in [
        ("search_symbol", json!({"query": "first"})),
        ("search_symbol", json!({"query": "missing_name"})),
        ("search_text", json!({"query": "missing_name"})),
        ("search_hybrid", json!({"query": "where is first"})),
        ("go_to_definition", json!({"path": "src/two.rs", "line": 1})),
        (
            "search_batch",
            json!({"probes": [
                {"id": "a", "kind": "symbol", "query": "first"},
                {"id": "b", "kind": "text", "query": "pub fn"},
            ]}),
        ),
        (
            "search_batch",
            json!({"probes": [
                probe(&id, "symbol", "missing_name"),
                probe(&other_id, "text", "missing_name"),
            ]}),
        ),
    ] {
        let mut arguments = arguments;
        arguments["repository_id"] = json!(id);
        let answer = server.call(tool, arguments).await.expect("first call");
        let actions = answer["next_actions"].as_array().cloned();
        proposed.extend(actions.unwrap_or_default());
    }
    for tool in [
        "search_text",
        "search_symbol",
        "document_symbols",
        "read_match",
        "workspace",
    ] {
        let is_proposed = proposed.iter().any(|action| action["tool"] == tool);
        assert!(is_proposed, "no {tool} in {proposed:?}");
    }
    for action in &proposed {
        let calls = [Some(action), action["arguments"].get("origin")];
        for call in calls.into_iter().flatten().filter(|call| !call.is_null()) {
            let answer = server
                .call(&text(&call["tool"]), call["arguments"].clone())
                .await;
            let answer = answer.unwrap_or_else(|error| panic!("{call} failed: {error}"));
            let shows_repository = call["tool"] != "workspace" || answer["repository"].is_object();
            assert!(shows_repository, "{call} answered {answer}");
        }
    }
}

#[tokio::test]
async fn an_absolute_path_names_the_repository_that_contains_it() {
    let fixture = Fixture::new();
    let (first, second) = (fixture.repository("first"), fixture.repository("second"));
    let nested = fixture.repository("second/nested");
    let server = Server::start(&[]).await;
    server.open(&first).await;
    server.open(&second).await;

    let file = second.join("src/lib.rs");
    let read = server.call("read_file", json!({ "path": file })).await;
    assert!(text(&read.expect("read file")).contains("pub fn second"));
    let symbols = server
        .call("document_symbols", json!({ "path": file }))
        .await
        .expect("outline");
    assert_eq!(symbols["symbols"][0]["symbol"], "second", "{symbols}");
    let definition = json!({"path": file, "line": 1, "column": 8});
    let definition = server
        .call("go_to_definition", definition)
        .await
        .expect("definition");
    assert_eq!(definition["matches"][0]["symbol"], "second", "{definition}");

    let outside = fixture.root.join("elsewhere.rs");
    let error = server
        .call("read_file", json!({ "path": outside }))
        .await
        .expect_err("file is in no open repository");
    assert!(message(&error).contains("in no open repository"), "{error}");

    server.open(&nested).await;
    let error = server
        .call("read_file", json!({ "path": nested.join("src/lib.rs") }))
        .await
        .expect_err("file is in two open repositories");
    assert!(message(&error).contains("in several"), "{error}");
}

#[tokio::test]
async fn a_handle_outlives_other_requests_and_never_leads_to_another_result() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    write(&root, "src/other.rs", "pub fn other() {}\n");
    let server = Server::start(&[&root]).await;

    let library = server
        .call("search_symbol", json!({"query": "library"}))
        .await
        .expect("search");
    assert_eq!(library["handle_expires"], "source_change");
    // Exceed the per-session result limit without evicting another client's handle.
    let mut other = Value::Null;
    for _ in 0..100 {
        other = server
            .call("search_symbol", json!({"query": "other"}))
            .await
            .expect("search");
    }
    let read = server
        .call("read_match", first_match(&library))
        .await
        .expect("handle still works");
    assert!(read.to_string().contains("pub fn library"), "{read}");
    let target = &library["matches"][0]["target_ref"];
    let definition = server
        .call("go_to_definition", json!({ "target": target }))
        .await
        .expect("target still works");
    assert_eq!(definition["matches"][0]["path"], "src/lib.rs");

    let mut mixed = first_match(&library);
    mixed["match_id"] = other["matches"][0]["match_id"].clone();
    let mut guessed = first_match(&library);
    guessed["match_id"] = json!("symbols:m1");
    for wrong in [mixed, guessed] {
        let error = server
            .call("read_match", wrong)
            .await
            .expect_err("pair was never issued");
        assert_eq!(error["data"]["error_code"], "STALE_HANDLE", "{error}");
    }

    write(&root, "src/lib.rs", "// moved\npub fn library() {}\n");
    server
        .call("read_match", first_match(&library))
        .await
        .expect_err("file has changed");
    server
        .call("read_match", first_match(&other))
        .await
        .expect("this file has not changed");

    // A restarted server can reuse local result numbers, but not handles.
    let restarted = Server::start(&[&root]).await;
    restarted
        .call("search_symbol", json!({"query": "library"}))
        .await
        .expect("search");
    let error = restarted
        .call("read_match", first_match(&other))
        .await
        .expect_err("handle is from another server");
    assert_eq!(error["data"]["error_code"], "STALE_HANDLE", "{error}");
}

#[tokio::test]
async fn impact_lists_every_call_of_a_function_that_calls_the_target_twice() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    let source = "pub fn target() {}\n\npub fn caller() {\n    target(); // first\n    target(); // second\n}\n";
    write(&root, "src/lib.rs", source);
    let server = Server::start(&[]).await;
    server.open(&root).await;

    // Wait for the Rust index to resolve both call sites.
    let query = json!({"symbol": "target"});
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let calls = server.call("incoming_calls", query.clone()).await;
        let calls = calls.expect("incoming calls");
        if calls["matches"].as_array().map(Vec::len) == Some(2) {
            break;
        }
        assert!(Instant::now() < deadline, "calls are missing: {calls}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let impact = server.call("impact_bundle", query).await.expect("impact");
    let sections = impact["sections"].as_array().expect("sections");
    let calls = sections
        .iter()
        .find(|section| section["section"] == "incoming_call")
        .expect("section of the calls");
    let rows = impact["incoming_calls"].as_array().expect("calls");
    let lines: Vec<_> = rows.iter().map(|row| row["call_line"].as_u64()).collect();
    assert_eq!(lines, [Some(4), Some(5)], "{impact}");
    assert_ne!(rows[0]["match_id"], rows[1]["match_id"]);
    for (row, label) in rows.iter().zip(["first", "second"]) {
        let read = server
            .call(
                "read_match",
                json!({
                    "result_handle": calls["result_handle"], "match_id": row["match_id"],
                    "before": 0, "after": 0, "presentation_mode": "json"
                }),
            )
            .await
            .expect("read the distinct invocation");
        assert_eq!(read["line"], row["call_line"]);
        assert!(text(&read["content"]).contains(label), "{read}");
        let caller = server
            .call("go_to_definition", json!({"target": row["target_ref"]}))
            .await
            .expect("navigate to the caller");
        assert_eq!(caller["matches"][0]["symbol"], "caller");
    }

    let proofs = calls["proof_targets"].as_array().expect("proofs");
    assert_eq!(proofs.len(), 2, "{calls}");
    let actions = impact["next_actions"].as_array().expect("actions");
    for proof in proofs {
        let action = actions
            .iter()
            .find(|action| action["id"] == proof["action_id"])
            .unwrap_or_else(|| panic!("no action for {proof} in {actions:?}"));
        let read = server
            .call(&text(&action["tool"]), action["arguments"].clone())
            .await
            .expect("proof can be read");
        assert!(read.to_string().contains("pub fn caller"), "{read}");
    }
}

#[tokio::test]
async fn a_continuation_returns_the_next_page_until_a_file_changes() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    for number in 0..5 {
        write(&root, &format!("src/page{number}.rs"), "// needle\n");
    }
    let server = Server::start(&[&root]).await;
    // Only a search in an indexed repository can continue.
    server.open(&root).await;
    let query = json!({"query": "needle", "limit": 2});
    let page = |token: &Value| {
        let mut query = query.clone();
        query["continuation"] = token.clone();
        query
    };

    let mut paths = Vec::new();
    let mut found = server
        .call("search_text", query.clone())
        .await
        .expect("search");
    let first_token = found["completeness"]["continuation"].clone();
    assert!(first_token.is_string(), "{found}");
    loop {
        let rows = found["matches"].as_array().expect("rows");
        paths.extend(rows.iter().map(|row| text(&row["path"])));
        let token = &found["completeness"]["continuation"];
        if token.is_null() {
            break;
        }
        found = server
            .call("search_text", page(token))
            .await
            .expect("next page");
    }
    let expected: Vec<_> = (0..5)
        .map(|number| format!("src/page{number}.rs"))
        .collect();
    assert_eq!(paths, expected);

    let mut other_query = page(&first_token);
    other_query["query"] = json!("pub fn");
    let error = server
        .call("search_text", other_query)
        .await
        .expect_err("token belongs to another search");
    assert!(message(&error).contains("scope"), "{error}");

    write(&root, "src/page0.rs", "// changed\n");
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.call("search_text", page(&first_token)).await.is_ok() {
        assert!(Instant::now() < deadline, "continuation outlived an edit");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// Validate scope before using the token's position to size the search result buffer.
#[tokio::test]
async fn a_structural_search_refuses_the_token_of_another_one_before_it_starts() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    write(&root, "src/two.rs", "fn one() {}\nfn two() {}\n");
    let server = Server::start(&[]).await;
    server.open(&root).await;
    let query = |query: &str, token: &Value| {
        let arguments = json!({
            "query": query, "language": "rust", "limit": 1, "continuation": token
        });
        server.call("search_structural", arguments)
    };

    let found = query("(function_item) @f", &Value::Null).await;
    let found = found.expect("first page");
    let token = &found["completeness"]["continuation"];
    let next = query("(function_item) @f", token).await.expect("next page");
    assert_ne!(found["matches"][0], next["matches"][0]);

    // A query error instead of a scope error would mean token validation ran too late.
    let error = query("(no_such_node) @f", token)
        .await
        .expect_err("token belongs to another search");
    assert!(message(&error).contains("scope"), "{error}");
}

#[tokio::test]
async fn an_unused_repository_loses_its_watcher_and_the_next_call_works_again() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    write(&root, "src/other.rs", "pub fn other() {}\n");
    let server = Server::start(&[&root]).await;
    server.frigg.test_set_kept_unused(Duration::from_secs(1));

    let symbol = |query| server.call("search_symbol", json!({ "query": query }));
    let library = symbol("library").await.expect("search");
    let other = symbol("other").await.expect("search");
    assert!(server.is_watching());
    server.wait_until_released().await;

    // The next request must detect edits made while the watcher was inactive.
    write(&root, "src/lib.rs", "pub fn renamed() {}\n");
    let renamed = symbol("renamed").await.expect("search");
    assert_eq!(renamed["matches"][0]["path"], "src/lib.rs", "{renamed}");
    assert!(server.is_watching());
    let gone = symbol("library").await.expect("search");
    assert_eq!(gone["matches"], json!([]), "{gone}");

    server
        .call("read_match", first_match(&library))
        .await
        .expect_err("file changed while nobody watched");
    let error = server
        .call("read_match", first_match(&other))
        .await
        .expect_err("nobody has used the repository for a while");
    assert_eq!(error["data"]["error_code"], "STALE_HANDLE", "{error}");
    server.wait_until_released().await;
}

#[tokio::test]
async fn the_handle_of_an_unused_repository_never_leads_to_another_file() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    write(&root, "src/first.rs", "// same text\n");
    write(&root, "src/second.rs", "// same text\n");
    let server = Server::start(&[&root]).await;
    // Handle expiry must not depend on watcher shutdown.
    server.frigg.set_watch_runtime(None);
    server
        .frigg
        .test_set_kept_unused(Duration::from_millis(200));

    let search = |file| {
        let arguments = json!({"query": "same text", "path_regex": file});
        server.call("search_text", arguments)
    };
    let first = search("first").await.expect("search");
    let deadline = Instant::now() + Duration::from_secs(20);
    // Space probes beyond the idle timeout because each probe uses the repository.
    while server.call("read_match", first_match(&first)).await.is_ok() {
        assert!(Instant::now() < deadline, "handle did not end");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    server.frigg.test_set_kept_unused(Duration::from_secs(3600));
    let second = search("second").await.expect("search");
    server
        .call("read_match", first_match(&second))
        .await
        .expect("handle is new");
    let error = server
        .call("read_match", first_match(&first))
        .await
        .expect_err("handle has ended");
    assert_eq!(error["data"]["error_code"], "STALE_HANDLE", "{error}");
}

// Cross the 1,024-file threshold for removing deleted files from the handle cache.
#[tokio::test]
async fn handles_keep_their_files_after_deleted_ones_are_forgotten() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    for file in 0..1100 {
        let path = format!("src/part{}/file{file}.rs", file / 100);
        write(&root, &path, "// same text\n");
    }
    let server = Server::start(&[&root]).await;
    let search = |part: usize| {
        let arguments =
            json!({"query": "same text", "path_regex": format!("part{part}/"), "limit": 100});
        server.call("search_text", arguments)
    };
    let mut found = Vec::new();
    for part in 0..10 {
        found.push(search(part).await.expect("search"));
    }
    std::fs::remove_dir_all(root.join("src/part0")).expect("delete files");
    for file in (100..1000).step_by(2) {
        let path = format!("src/part{}/file{file}.rs", file / 100);
        std::fs::remove_file(root.join(path)).expect("delete file");
    }
    found.push(search(10).await.expect("search"));

    let mut read = 0;
    for part in &found {
        let rows = part["matches"].as_array().expect("search returns rows");
        assert_eq!(rows.len(), 100);
        for row in rows.iter().step_by(33) {
            let arguments = json!({
                "result_handle": part["result_handle"],
                "match_id": row["match_id"],
                "presentation_mode": "json",
            });
            let answer = server.call("read_match", arguments).await;
            if root.join(text(&row["path"])).exists() {
                assert_eq!(answer.expect("file is there")["path"], row["path"]);
                read += 1;
            } else {
                answer.expect_err("file is deleted");
            }
        }
    }
    assert!(read > 10, "{read}");
}

#[tokio::test]
async fn a_call_that_panics_is_answered_and_releases_its_repository() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    let server = Server::start(&[&root]).await;
    server.frigg.test_set_kept_unused(Duration::from_secs(1));
    server
        .frigg
        .set_tool_call_display_sink(Some(Arc::new(|event| {
            assert_ne!(event.tool_name, "search_symbol", "no luck");
        })));

    for _ in 0..2 {
        let call = server.call("search_symbol", json!({"query": "library"}));
        let error = tokio::time::timeout(Duration::from_secs(20), call)
            .await
            .expect("the client gets an answer")
            .expect_err("the call panics");
        assert_eq!(error["code"], -32603, "{error}");
        assert!(message(&error).contains("no luck"), "{error}");
        let found = server.search(json!({"query": "library"})).await;
        assert_eq!(found, Ok(vec!["src/lib.rs".to_owned()]));
    }
    server.wait_until_released().await;
}

#[tokio::test]
async fn a_repository_closes_with_the_last_client_that_opened_it() {
    let fixture = Fixture::new();
    let root = fixture.repository("library");
    let server = Server::start(&[]).await;
    let close = |key: &Value| server.call("workspace", json!({ "close_key": key }));

    let opened = server.open(&root).await;
    let id = repository_id(&opened);
    let first_key = &opened["close_key"];
    let second_key = &server.open(&root).await["close_key"];
    assert_ne!(first_key, second_key);
    // A status read must not acquire another close key.
    let status = json!({ "repository_id": id });
    let status = server.call("workspace", status).await.expect("status");
    assert_eq!(status["repository"]["repository_id"], id);
    assert!(status.get("close_key").is_none(), "{status}");

    // Reusing the first key must not release the second client's claim.
    for already_used in [false, true, true] {
        let answer = close(first_key).await.expect("use key");
        assert_eq!(answer["closing"]["state"], "open_for_other_clients");
        assert_eq!(answer["closing"]["repository_id"], id);
        let flag = answer["closing"].get("key_already_used").is_some();
        assert_eq!(flag, already_used, "{answer}");
        let found = server.search(json!({"query": "library"})).await;
        assert_eq!(found, Ok(vec!["src/lib.rs".to_owned()]));
    }
    let found = server
        .call("search_text", json!({"query": "library"}))
        .await
        .expect("search");
    let answer = close(second_key).await.expect("use key");
    assert_eq!(answer["closing"]["state"], "closed");
    assert_eq!(answer["closing"]["repository_id"], id);
    assert_eq!(answer["open_repository_total"], 0, "{answer}");

    let named = json!({"query": "library", "repository_id": id});
    let error = server.search(named).await.expect_err("it is closed");
    assert!(message(&error).contains("is not open"), "{error}");
    // Closing the last repository must not implicitly open the test's working directory.
    let error = server
        .search(json!({"query": "library"}))
        .await
        .expect_err("nothing is open");
    assert!(message(&error).contains("No repository is open"), "{error}");
    let error = server
        .call("read_match", first_match(&found))
        .await
        .expect_err("handles end with the repository");
    assert_eq!(error["data"]["error_code"], "STALE_HANDLE", "{error}");

    // A reopened repository must reject the effects of previously consumed keys.
    let third_key = &server.open(&root).await["close_key"];
    for old_key in [first_key, second_key] {
        let answer = close(old_key).await.expect("use old key");
        assert_eq!(answer["closing"]["key_already_used"], true, "{answer}");
    }
    let found = server.search(json!({"query": "library"})).await;
    assert_eq!(found, Ok(vec!["src/lib.rs".to_owned()]));
    let answer = close(third_key).await.expect("use key");
    assert_eq!(answer["closing"]["state"], "closed");

    for wrong in [json!("AQID"), json!("not a key")] {
        close(&wrong).await.expect_err("key was never issued");
    }
    let other_server = Server::start(&[]).await;
    other_server.open(&root).await;
    other_server
        .call("workspace", json!({ "close_key": third_key }))
        .await
        .expect_err("key is from another server");
}

#[tokio::test]
async fn configured_and_deleted_repositories_need_no_key() {
    let fixture = Fixture::new();
    let configured = fixture.repository("configured");
    let worktree = fixture.repository("worktree");
    let server = Server::start(&[&configured]).await;

    let opened = server.open(&configured).await;
    assert!(opened.get("close_key").is_none(), "{opened}");
    let worktree_id = repository_id(&server.open(&worktree).await);
    server
        .search(json!({"query": "pub fn"}))
        .await
        .expect_err("two repositories are open");

    std::fs::remove_dir_all(&worktree).expect("delete worktree");
    let found = server.search(json!({"query": "pub fn"})).await;
    assert_eq!(found, Ok(vec!["src/lib.rs".to_owned()]));
    let named = json!({"query": "pub fn", "repository_id": worktree_id});
    let error = server.search(named).await.expect_err("it was deleted");
    assert!(message(&error).contains("is not open"), "{error}");

    // Recreating the same path does not transfer the old watcher to the new repository.
    fixture.repository("worktree");
    server.open(&worktree).await;
    write(&worktree, "src/lib.rs", "pub fn edited() {}\n");
    let query = json!({"query": "edited", "repository_id": worktree_id});
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.search(query.clone()).await != Ok(vec!["src/lib.rs".to_owned()]) {
        assert!(Instant::now() < deadline, "edit was not noticed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Long lines keep [`slow_query`] in flight during close and disconnect tests.
fn slow_repository(fixture: &Fixture) -> PathBuf {
    let root = fixture.repository("slow");
    let line = "abcdefghij klmnopqrst uvwxyz 0123456789 ".repeat(500);
    for number in 0..10 {
        write(&root, &format!("slow{number}.txt"), &line);
    }
    root
}

/// The failing uppercase alternative rescans the remaining line at each `a`.
fn slow_query() -> Value {
    json!({"query": "[a-z0-9 ]*[A-Z]|a", "pattern_type": "regex", "limit": 1})
}

#[tokio::test]
async fn closing_waits_for_the_calls_that_are_running() {
    let fixture = Fixture::new();
    let root = slow_repository(&fixture);
    let server = Server::start(&[]).await;
    let opened = server.open(&root).await;

    let search = async {
        let found = server.call("search_text", slow_query()).await;
        (Instant::now(), found)
    };
    let close = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let key = json!({ "close_key": opened["close_key"] });
        let answer = server.call("workspace", key).await.expect("close");
        assert_eq!(answer["closing"]["state"], "closed");
        Instant::now()
    };
    let ((searched_at, found), closed_at) = tokio::join!(search, close);
    assert!(closed_at < searched_at, "the search ended before the close");
    let found = found.expect("a running call keeps its repository");
    assert_eq!(found["total_matches"], 5_000, "{found}");
    server
        .search(json!({"query": "slow"}))
        .await
        .expect_err("the repository is closed");
}

#[tokio::test]
async fn a_search_stops_when_its_client_disconnects() {
    let fixture = Fixture::new();
    let root = slow_repository(&fixture);
    let server = Server::start(&[&root]).await;
    let finished = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&finished);
    server
        .frigg
        .set_tool_call_display_sink(Some(Arc::new(move |event| {
            assert_eq!(event.session_id, "server");
            counter.fetch_add(1, Ordering::Relaxed);
        })));

    let started = Instant::now();
    server
        .call("search_text", slow_query())
        .await
        .expect("search");
    let search_time = started.elapsed();
    assert_eq!(finished.load(Ordering::Relaxed), 1);

    let params = json!({"name": "search_text", "arguments": slow_query()});
    let request = server
        .request("tools/call", params)
        .timeout(search_time / 4);
    let answer = async { request.send().await?.text().await };
    answer.await.expect_err("client gives up");
    tokio::time::sleep(search_time * 2).await;
    assert_eq!(finished.load(Ordering::Relaxed), 1, "the search went on");
}

#[tokio::test]
async fn repositories_of_a_session_are_not_open_for_requests_without_one() {
    let fixture = Fixture::new();
    let (shared, own) = (fixture.repository("shared"), fixture.repository("own"));
    let server = Server::start(&[&shared]).await;
    let send = |session: Option<String>, body: Value| {
        let mut request = server
            .client
            .post(&server.url)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-11-25")
            .json(&body);
        if let Some(session) = session {
            request = request.header("mcp-session-id", session);
        }
        request.send()
    };
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": {"name": "session", "version": "1"}
    }});
    let response = send(None, initialize).await.expect("initialize");
    assert_eq!(response.status(), StatusCode::OK);
    let session = response.headers()["mcp-session-id"]
        .to_str()
        .expect("session id is text")
        .to_owned();
    drop(response.text().await);
    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    send(Some(session.clone()), initialized)
        .await
        .expect("notify");
    let call = |arguments: Value| {
        let body = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "workspace", "arguments": arguments
        }});
        let response = send(Some(session.clone()), body);
        async move {
            let body = response.await.expect("call").text().await.expect("body");
            let data = body
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .find(|data| data.contains("structuredContent"))
                .unwrap_or_else(|| panic!("no result in {body}"));
            let message: Value = serde_json::from_str(data).expect("answer is JSON");
            message["result"]["structuredContent"].clone()
        }
    };

    let opened = call(json!({ "path": own })).await;
    let own_id = repository_id(&opened);
    let shared_query = json!({"query": "pub fn"});
    let found = server.call("search_text", shared_query).await;
    let excerpt = &found.expect("only the configured one is open")["matches"][0]["excerpt"];
    assert_eq!(excerpt, "pub fn shared() {}");

    // A session's close key cannot close the shared sessionless repository.
    server.open(&own).await;
    let answer = call(json!({ "close_key": opened["close_key"] })).await;
    assert_eq!(answer["closing"]["state"], "closed");
    assert_eq!(answer["closing"]["repository_id"], own_id);
    let query = json!({"query": "pub fn", "repository_id": own_id});
    let found = server.search(query).await;
    assert_eq!(found, Ok(vec!["src/lib.rs".to_owned()]));
    let again = call(json!({ "close_key": opened["close_key"] })).await;
    assert_eq!(again["closing"]["key_already_used"], true, "{again}");
}
