#![allow(clippy::panic)]

//! Integration smoke tests for RMCP's service/protocol layer around Frigg's server handler.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use frigg::mcp::{
    FriggMcpServer,
    tool_surface::{ToolSurfaceProfile, manifest_for_tool_surface_profile},
    types::{
        DocumentSymbolsParams, NextAction, NextActionId, NextActionRole, NextActionTarget,
        PUBLIC_WRITE_TOOL_NAMES, ResponseMode,
    },
};
use frigg::settings::{
    FriggConfig, SemanticRuntimeConfig, SemanticRuntimeCredentials, SemanticRuntimeProvider,
};
use rmcp::{
    ClientHandler, ClientLifecycleMode, ClientServiceExt, ServiceError, ServiceExt,
    model::{
        CallToolRequestParams, ClientConfig, ContentBlock, ErrorCode, ErrorData,
        GetPromptRequestParams, GetSkillRequestParams, ProtocolVersion, ReadResourceRequestParams,
        ResourceContents, SkillResource, SkillResources, Tool,
    },
};
use serde_json::{Value, json};

const SUPPORT_MATRIX_RESOURCE_URI: &str = "frigg://policy/support-matrix.json";
const SEMANTIC_MODELS_RESOURCE_URI: &str = "frigg://policy/semantic-models.json";
const SHELL_REPLACEMENT_MAP_RESOURCE_URI: &str = "frigg://policy/shell-replacement-map.json";
const ROUTING_GUIDE_PROMPT_NAME: &str = "frigg-routing-guide";
const MISSING_POLICY_RESOURCE_URI: &str = "frigg://policy/missing.json";
const MAX_TOOL_DESCRIPTION_CHARS: usize = 140;
const MAX_SCHEMA_DESCRIPTION_CHARS: usize = 180;

#[derive(Debug, Clone)]
struct VersionedClient {
    protocol_version: ProtocolVersion,
}

impl ClientHandler for VersionedClient {
    fn get_info(&self) -> ClientConfig {
        let mut info = ClientConfig::default();
        info.protocol_version = self.protocol_version.clone();
        info
    }
}

async fn tools_list_for_profile(profile: ToolSurfaceProfile) -> Vec<Tool> {
    let config = FriggConfig::from_optional_workspace_roots(Vec::new())
        .expect("empty serving config must be valid");
    let server = FriggMcpServer::new_with_runtime_options(
        config,
        matches!(profile, ToolSurfaceProfile::Extended),
    );
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    let server_handle = tokio::spawn(async move {
        let service = server
            .serve(server_transport)
            .await
            .expect("server should initialize over duplex transport");
        service
            .waiting()
            .await
            .expect("server service should finish cleanly");
    });
    let client = ().serve(client_transport).await.expect("client should initialize");
    let tools = client
        .list_tools(None)
        .await
        .expect("tools/list should route through RMCP")
        .tools;
    client.cancel().await.expect("client should cancel");
    server_handle.await.expect("server task should join");
    tools
}

fn canonical_fixture_actions() -> Vec<NextAction> {
    let cases = [
        ("workspace", json!({})),
        ("list_files", json!({})),
        ("read_file", json!({"path": "src/lib.rs"})),
        (
            "read_match",
            json!({"result_handle": "result-1", "match_id": "search:m1"}),
        ),
        (
            "explore",
            json!({"path": "src/lib.rs", "operation": "probe"}),
        ),
        ("search_text", json!({"query": "needle"})),
        ("search_hybrid", json!({"query": "needle"})),
        ("search_symbol", json!({"query": "needle"})),
        (
            "search_batch",
            json!({"probes": [
                {"id": "text", "kind": "text", "query": "needle"},
                {"id": "symbol", "kind": "symbol", "query": "needle"}
            ]}),
        ),
        ("find_references", json!({})),
        ("go_to_definition", json!({})),
        ("find_declarations", json!({})),
        ("find_implementations", json!({})),
        ("incoming_calls", json!({})),
        ("outgoing_calls", json!({})),
        ("document_symbols", json!({"path": "src/lib.rs"})),
        ("inspect_syntax_tree", json!({"path": "src/lib.rs"})),
        ("search_structural", json!({"query": "(function_item)"})),
        ("impact_bundle", json!({"symbol": "needle"})),
    ];
    let mut actions = cases
        .into_iter()
        .enumerate()
        .map(|(index, (tool, arguments))| {
            let target: NextActionTarget = serde_json::from_value(json!({
                "tool": tool,
                "arguments": arguments,
            }))
            .unwrap_or_else(|error| panic!("{tool} canonical fixture must deserialize: {error}"));
            NextAction {
                id: NextActionId(format!("protocol:{index}")),
                role: NextActionRole::Retry,
                order: 0,
                dependencies: Vec::new(),
                target,
                reason: "protocol schema proof".to_owned(),
            }
        })
        .collect::<Vec<_>>();
    let result_target = json!({
        "kind": "result_match",
        "result_handle": "result-1",
        "match_id": "search:m1",
        "target_scope": "018f0000000070008000000000000000",
    });
    let stable_target = json!({
        "kind": "stable_symbol",
        "repository_id": "repo-1",
        "stable_symbol_id": "scip-rust pkg repo#src/lib.rs::needle",
        "snapshot_token": "root-signature-1",
    });
    for target in [result_target, stable_target] {
        for tool in [
            "find_references",
            "go_to_definition",
            "find_declarations",
            "find_implementations",
            "incoming_calls",
            "outgoing_calls",
            "impact_bundle",
        ] {
            let typed_target: NextActionTarget = serde_json::from_value(json!({
                "tool": tool,
                "arguments": {"target": target.clone()},
            }))
            .unwrap_or_else(|error| {
                panic!("{tool} target-bearing fixture must deserialize: {error}")
            });
            let index = actions.len();
            actions.push(NextAction {
                id: NextActionId(format!("protocol:{index}")),
                role: NextActionRole::Retry,
                order: 0,
                dependencies: Vec::new(),
                target: typed_target,
                reason: "protocol target schema proof".to_owned(),
            });
        }
    }
    actions
}

fn assert_actions_validate_against_live_schemas(profile: ToolSurfaceProfile, tools: &[Tool]) {
    let schemas = tools
        .iter()
        .map(|tool| {
            (
                tool.name.to_string(),
                Value::Object(tool.input_schema.as_ref().clone()),
            )
        })
        .collect::<HashMap<_, _>>();
    let actions = canonical_fixture_actions();
    assert_eq!(
        actions.len(),
        33,
        "every NextActionTarget variant plus both target-ref families need fixtures"
    );
    let active_names = manifest_for_tool_surface_profile(profile)
        .tool_names
        .into_iter()
        .collect::<BTreeSet<_>>();

    for action in actions {
        let serialized = serde_json::to_value(&action).expect("canonical action serializes");
        let tool = serialized["tool"]
            .as_str()
            .expect("canonical action tool is a string");
        assert!(
            !tool.starts_with("playbook_"),
            "{} canonical actions must never target playbook tools",
            profile.as_str()
        );
        assert!(
            active_names.contains(tool),
            "{} active surface must expose canonical target {tool}",
            profile.as_str()
        );
        let schema = schemas
            .get(tool)
            .unwrap_or_else(|| panic!("tools/list must expose canonical target {tool}"));
        let validator = jsonschema::validator_for(schema)
            .unwrap_or_else(|error| panic!("{tool} inputSchema must compile: {error}"));
        let arguments = serialized
            .get("arguments")
            .expect("canonical action serializes arguments");
        if let Err(error) = validator.validate(arguments) {
            panic!(
                "{} canonical {tool} arguments violate live inputSchema: {error}",
                profile.as_str()
            );
        }
    }
}

#[tokio::test]
async fn canonical_next_actions_validate_against_live_rmcp_schemas_on_all_profiles() {
    for profile in ToolSurfaceProfile::ALL {
        let tools = tools_list_for_profile(profile).await;
        assert_actions_validate_against_live_schemas(profile, &tools);
    }
}

#[tokio::test]
async fn bundled_amp_skill_filter_exposes_the_live_core_surface() {
    let config: Value = serde_json::from_str(include_str!(
        "../../../skills/frigg-first-code-search/mcp.json"
    ))
    .expect("bundled Amp MCP config");
    let filter = config["frigg"]["includeTools"]
        .as_array()
        .expect("explicit tool filter");
    let allowed = filter
        .iter()
        .map(|name| name.as_str().expect("tool name"))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        allowed.len(),
        filter.len(),
        "no duplicate allowlist entries"
    );
    let tools = tools_list_for_profile(ToolSurfaceProfile::Core).await;
    let live = tools
        .iter()
        .map(|tool| tool.name.as_ref())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        allowed, live,
        "the installed skill must not hide symbol, batch, or navigation tools"
    );
}

/// Prove against actual RMCP descriptors that workspace keeps the additive freshness contract
/// while preserving the compatibility fields. The router surface, rather than a hand-maintained
/// list, remains the authority for capability membership.
#[tokio::test]
async fn workspace_freshness_schema_and_live_surface_are_read_only_and_complete() {
    assert!(
        PUBLIC_WRITE_TOOL_NAMES.is_empty(),
        "workspace freshness must not introduce a public write/reindex surface"
    );

    for profile in ToolSurfaceProfile::ALL {
        let tools = tools_list_for_profile(profile).await;
        let actual_names = tools
            .iter()
            .map(|tool| tool.name.to_string())
            .collect::<BTreeSet<_>>();
        let expected_names = manifest_for_tool_surface_profile(profile)
            .tool_names
            .into_iter()
            .collect::<BTreeSet<_>>();
        assert_eq!(
            actual_names,
            expected_names,
            "{} tools/list must exactly match the live capability surface",
            profile.as_str()
        );
        assert!(
            !actual_names.iter().any(|name| name.contains("index")),
            "{} tools/list must not expose CLI-only index repair: {actual_names:?}",
            profile.as_str()
        );

        let workspace = tool_named(&tools, "workspace");
        let output = workspace
            .output_schema
            .as_ref()
            .expect("workspace must publish an outputSchema");
        let output_properties = schema_properties(output, "workspace outputSchema");
        for field in [
            "freshness",
            "recommended_action",
            "gate_hint",
            "fresh_enough_for",
        ] {
            assert!(
                output_properties.contains_key(field),
                "workspace outputSchema must retain `{field}`"
            );
        }
        for field in [
            "snapshot",
            "continuous",
            "post_edit",
            "dirty_scope",
            "changed_paths_since_snapshot",
            "tool_capabilities",
            "source_basis",
            "availability",
            "path_scope",
            "required_recovery",
        ] {
            assert!(
                schema_contains_key(&Value::Object(output.as_ref().clone()), field),
                "workspace outputSchema must expose freshness `{field}`"
            );
        }
    }
}

#[tokio::test]
async fn live_navigation_schemas_publish_closed_target_refs_and_impact_alternatives() {
    let result_target = json!({
        "kind": "result_match",
        "result_handle": "result-1",
        "match_id": "search:m1",
        "target_scope": "018f0000000070008000000000000000",
    });
    let stable_target = json!({
        "kind": "stable_symbol",
        "repository_id": "repo-1",
        "stable_symbol_id": "scip-rust pkg repo#src/lib.rs::needle",
        "snapshot_token": "root-signature-1",
    });

    for profile in ToolSurfaceProfile::ALL {
        let tools = tools_list_for_profile(profile).await;
        let schemas = tools
            .iter()
            .map(|tool| {
                (
                    tool.name.to_string(),
                    Value::Object(tool.input_schema.as_ref().clone()),
                )
            })
            .collect::<HashMap<_, _>>();
        for tool in [
            "find_references",
            "go_to_definition",
            "find_declarations",
            "find_implementations",
            "incoming_calls",
            "outgoing_calls",
        ] {
            let schema = schemas
                .get(tool)
                .unwrap_or_else(|| panic!("tools/list must expose {tool}"));
            let validator = jsonschema::validator_for(schema)
                .unwrap_or_else(|error| panic!("{tool} inputSchema must compile: {error}"));
            for target in [&result_target, &stable_target] {
                validator
                    .validate(&json!({"target": target}))
                    .unwrap_or_else(|error| {
                        panic!("{tool} must accept a complete target_ref: {error}")
                    });
            }
            for invalid_target in [
                json!({
                    "kind": "result_match",
                    "result_handle": "result-1",
                    "match_id": "search:m1",
                    "target_scope": "scope",
                    "unknown": true,
                }),
                json!({
                    "kind": "stable_symbol",
                    "repository_id": "repo-1",
                    "stable_symbol_id": "symbol-1",
                    "snapshot_token": "snapshot-1",
                    "unknown": true,
                }),
                json!({"kind": "unknown_target", "identity": "x"}),
                json!({
                    "kind": "result_match",
                    "result_handle": "",
                    "match_id": "search:m1",
                    "target_scope": "scope",
                }),
                json!({
                    "kind": "stable_symbol",
                    "repository_id": "repo-1",
                    "stable_symbol_id": "",
                    "snapshot_token": "snapshot-1",
                }),
            ] {
                assert!(
                    validator
                        .validate(&json!({"target": invalid_target}))
                        .is_err(),
                    "{} {tool} target schema must reject {invalid_target}",
                    profile.as_str()
                );
            }
        }

        let impact = schemas
            .get("impact_bundle")
            .expect("tools/list must expose impact_bundle");
        let validator =
            jsonschema::validator_for(impact).expect("impact_bundle inputSchema must compile");
        validator
            .validate(&json!({"target": result_target}))
            .expect("impact_bundle must accept target-only requests");
        validator
            .validate(&json!({"symbol": "needle"}))
            .expect("impact_bundle must preserve legacy symbol requests");
        for invalid in [
            json!({}),
            json!({"symbol": ""}),
            json!({"target": stable_target, "symbol": "needle"}),
        ] {
            assert!(
                validator.validate(&invalid).is_err(),
                "{} impact_bundle schema must reject {invalid}",
                profile.as_str()
            );
        }
    }
}

#[tokio::test]
async fn rmcp_service_routes_policy_resources_and_prompts() {
    let config = FriggConfig::from_optional_workspace_roots(Vec::new())
        .expect("empty serving config must be valid");
    let server = FriggMcpServer::new(config);
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);

    let server_handle = tokio::spawn(async move {
        let service = server
            .serve(server_transport)
            .await
            .expect("server should initialize over duplex transport");
        service
            .waiting()
            .await
            .expect("server service should finish cleanly");
    });

    let client =
        ().serve(client_transport)
            .await
            .expect("client should initialize over duplex transport");

    let tools = client
        .list_tools(None)
        .await
        .expect("tools/list should route through RMCP");
    assert_tools_list_descriptions_are_concise(&tools.tools);
    assert_collection_contracts_are_discoverable(&tools.tools);

    let read_file = tool_named(&tools.tools, "read_file");
    let read_file_annotations = read_file
        .annotations
        .as_ref()
        .expect("read_file should publish annotations");
    assert_eq!(read_file_annotations.read_only_hint, Some(true));
    assert_eq!(read_file_annotations.destructive_hint, Some(false));
    assert_eq!(read_file_annotations.idempotent_hint, Some(true));
    assert_schema_object(&read_file.input_schema, "read_file inputSchema");

    let workspace = tool_named(&tools.tools, "workspace");
    let workspace_annotations = workspace
        .annotations
        .as_ref()
        .expect("workspace should publish annotations");
    assert_eq!(workspace_annotations.read_only_hint, Some(true));
    assert_eq!(workspace_annotations.destructive_hint, Some(false));
    assert_eq!(workspace_annotations.idempotent_hint, Some(false));
    assert_schema_object(&workspace.input_schema, "workspace inputSchema");

    let document_symbols = tool_named(&tools.tools, "document_symbols");
    let output_schema = document_symbols
        .output_schema
        .as_ref()
        .expect("document_symbols should publish outputSchema");
    assert_schema_object(output_schema, "document_symbols outputSchema");
    let metadata_tools = [
        "search_symbol",
        "find_references",
        "go_to_definition",
        "find_declarations",
        "find_implementations",
        "incoming_calls",
        "outgoing_calls",
        "document_symbols",
        "inspect_syntax_tree",
        "search_structural",
    ];
    for tool_name in metadata_tools {
        let schema = tool_named(&tools.tools, tool_name)
            .output_schema
            .as_ref()
            .unwrap_or_else(|| panic!("{tool_name} should publish outputSchema"));
        let required = schema
            .get("required")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert!(
            !required.iter().any(|field| field == "metadata"),
            "{tool_name} outputSchema must permit compact responses to omit metadata"
        );
        let metadata_schema = schema
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|properties| properties.get("metadata"))
            .unwrap_or_else(|| panic!("{tool_name} outputSchema should include metadata"));
        let object_fixture = json!({"freshness_basis": "manifest"});
        let validator = jsonschema::validator_for(metadata_schema)
            .unwrap_or_else(|error| panic!("{tool_name} metadata schema must compile: {error}"));
        validator.validate(&object_fixture).unwrap_or_else(|error| {
            panic!("{tool_name} metadata schema must retain its object type: {error}")
        });
        for invalid in [
            json!(null),
            json!([]),
            json!("not metadata"),
            json!(42),
            json!(false),
        ] {
            assert!(
                validator.validate(&invalid).is_err(),
                "{tool_name} metadata schema must reject non-object {invalid}"
            );
        }
    }

    let fixture =
        std::env::temp_dir().join(format!("frigg-outline-schema-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(fixture.join("src")).expect("fixture source directory");
    std::fs::create_dir(fixture.join(".git")).expect("fixture repository marker");
    std::fs::write(fixture.join("src/lib.rs"), "pub fn schema_witness() {}\n")
        .expect("fixture source");
    let fixture_server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![fixture.clone()]).expect("fixture configuration"),
    );
    let document_symbols_schema = Value::Object(output_schema.as_ref().clone());
    let output_validator = jsonschema::validator_for(&document_symbols_schema)
        .expect("document_symbols outputSchema must compile");
    for mode in [ResponseMode::Compact, ResponseMode::Full] {
        let response = fixture_server
            .document_symbols(rmcp::handler::server::wrapper::Parameters(
                DocumentSymbolsParams {
                    path: "src/lib.rs".to_owned(),
                    response_mode: Some(mode),
                    ..Default::default()
                },
            ))
            .await
            .expect("real outline response")
            .0;
        assert_eq!(response.symbols.len(), 1);
        assert_eq!(response.symbols[0].symbol, "schema_witness");
        let serialized = serde_json::to_value(response).unwrap_or_else(|error| {
            panic!("{mode:?} document_symbols response serializes: {error}")
        });
        assert_eq!(
            serialized.get("metadata").is_some(),
            mode == ResponseMode::Full,
            "{mode:?} serialization must match metadata presentation"
        );
        output_validator
            .validate(&serialized)
            .unwrap_or_else(|error| {
                panic!(
                    "actual {mode:?} document_symbols response must satisfy outputSchema: {error}"
                )
            });
    }
    drop(fixture_server);
    std::fs::remove_dir_all(fixture).expect("remove fixture");

    let explore = tool_named(&tools.tools, "explore");
    let explore_schema = Value::Object(explore.input_schema.as_ref().clone());
    let explore_validator =
        jsonschema::validator_for(&explore_schema).expect("explore inputSchema must compile");
    for operation in ["probe", "zoom", "refine"] {
        explore_validator
            .validate(&json!({"path": "src/lib.rs", "operation": operation}))
            .unwrap_or_else(|error| {
                panic!("explore.operation={operation} must be declared: {error}")
            });
    }
    assert!(
        explore_validator
            .validate(&json!({"path": "src/lib.rs", "operation": "unknown"}))
            .is_err(),
        "explore.operation must remain a closed enum"
    );

    let resources = client
        .list_resources(None)
        .await
        .expect("resources/list should route through RMCP");
    assert!(
        resources
            .resources
            .iter()
            .any(|resource| resource.uri == SUPPORT_MATRIX_RESOURCE_URI),
        "resources/list should expose the support matrix resource"
    );
    assert!(
        resources
            .resources
            .iter()
            .any(|resource| resource.uri == SEMANTIC_MODELS_RESOURCE_URI),
        "resources/list should expose the semantic-models scoreboard resource"
    );
    assert!(
        resources
            .resources
            .iter()
            .any(|resource| resource.uri == SHELL_REPLACEMENT_MAP_RESOURCE_URI),
        "resources/list should expose the shell replacement map resource"
    );

    let support_matrix = client
        .read_resource(ReadResourceRequestParams::new(SUPPORT_MATRIX_RESOURCE_URI))
        .await
        .expect("resources/read should route through RMCP");
    let ResourceContents::TextResourceContents { uri, text, .. } = &support_matrix.contents[0]
    else {
        panic!("support matrix should be returned as text resource contents");
    };
    assert_eq!(uri, SUPPORT_MATRIX_RESOURCE_URI);
    assert!(
        text.contains("\"schema_id\": \"frigg.policy.support_matrix.v4\""),
        "support matrix should contain the expected policy schema"
    );

    let semantic_models = client
        .read_resource(ReadResourceRequestParams::new(SEMANTIC_MODELS_RESOURCE_URI))
        .await
        .expect("resources/read should route semantic-models through RMCP");
    let ResourceContents::TextResourceContents { uri, text, .. } = &semantic_models.contents[0]
    else {
        panic!("semantic models should be returned as text resource contents");
    };
    assert_eq!(uri, SEMANTIC_MODELS_RESOURCE_URI);
    assert!(
        text.contains("\"schema_id\": \"frigg.policy.semantic_models.v1\""),
        "semantic models should contain the expected policy schema"
    );
    assert!(
        text.contains("\"quality_scores\": \"curated\""),
        "semantic models must use curated catalog quality, not a live leaderboard"
    );

    let replacement_map = client
        .read_resource(ReadResourceRequestParams::new(
            SHELL_REPLACEMENT_MAP_RESOURCE_URI,
        ))
        .await
        .expect("resources/read should route shell replacement map through RMCP");
    let ResourceContents::TextResourceContents { uri, text, .. } = &replacement_map.contents[0]
    else {
        panic!("shell replacement map should be returned as text resource contents");
    };
    assert_eq!(uri, SHELL_REPLACEMENT_MAP_RESOURCE_URI);
    assert!(
        text.contains("\"schema_id\": \"frigg.policy.shell_replacement_map.v1\""),
        "shell replacement map should contain the expected policy schema"
    );

    let prompts = client
        .list_prompts(None)
        .await
        .expect("prompts/list should route through RMCP");
    assert!(
        prompts
            .prompts
            .iter()
            .any(|prompt| prompt.name == ROUTING_GUIDE_PROMPT_NAME),
        "prompts/list should expose the routing guide prompt"
    );

    let routing_prompt = client
        .get_prompt(GetPromptRequestParams::new(ROUTING_GUIDE_PROMPT_NAME))
        .await
        .expect("prompts/get should route through RMCP");
    assert!(
        routing_prompt.messages.iter().any(|message| {
            matches!(
                &message.content,
                ContentBlock::ResourceLink(resource)
                    if resource.uri == SUPPORT_MATRIX_RESOURCE_URI
            )
        }),
        "routing prompt should link the support matrix resource"
    );

    client.cancel().await.expect("client should cancel");
    server_handle.await.expect("server task should join");
}

#[tokio::test]
async fn every_call_sees_the_changes_before_it_without_a_watcher() {
    let root = std::env::temp_dir().join(format!("frigg-unwatched-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(root.join("src")).expect("fixture source directory");
    std::fs::create_dir(root.join(".git")).expect("fixture repository marker");
    let source = |number: usize| format!("pub fn needle_{number}() {{}}\n");
    std::fs::write(root.join("src/file0.rs"), source(0)).expect("fixture source");
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![root.clone()]).expect("fixture configuration"),
    );
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let service = server.serve(server_transport).await.expect("server starts");
        service.waiting().await
    });
    let client = ().serve(client_transport).await.expect("client starts");
    let call = async |tool: &'static str, arguments: Value| {
        let arguments = arguments.as_object().expect("an object").clone();
        let request = CallToolRequestParams::new(tool).with_arguments(arguments);
        let result = client.call_tool(request).await.expect("the call succeeds");
        serde_json::to_string(&result.structured_content).expect("an answer")
    };
    call("workspace", json!({ "path": root })).await;

    let tools = [
        ("search_text", "query"),
        ("search_hybrid", "query"),
        ("search_symbol", "query"),
        ("go_to_definition", "symbol"),
        ("find_references", "symbol"),
    ];
    for (tool, argument) in tools {
        call(tool, json!({ argument: "needle_0" })).await;
    }
    for (number, (tool, argument)) in (1..).zip(tools) {
        let file = format!("src/file{number}.rs");
        std::fs::write(root.join(&file), source(number)).expect("new source");
        let answer = call(tool, json!({ argument: format!("needle_{number}") })).await;
        assert!(answer.contains(&file), "{tool} misses a new file: {answer}");
    }

    let edit_keeping_size_and_date = |number| {
        let file = root.join("src/file0.rs");
        let written_at = std::fs::metadata(&file).and_then(|found| found.modified());
        std::fs::write(&file, source(number)).expect("edited source");
        std::fs::File::options()
            .write(true)
            .open(&file)
            .and_then(|file| file.set_modified(written_at?))
            .expect("the date should be writable");
    };
    let expect_edit = async |number, when: &str| {
        for (tool, argument) in tools {
            let answer = call(tool, json!({ argument: format!("needle_{number}") })).await;
            assert!(
                answer.contains("src/file0.rs"),
                "{tool} misses the edit {when}: {answer}"
            );
        }
        // No line of this file has the words of the question, so it shows one that the index knows.
        let answer = call(
            "search_hybrid",
            json!({ "query": "the entry point of file0" }),
        )
        .await;
        let answer = serde_json::from_str::<Value>(&answer).expect("an answer");
        let matches = answer["matches"].as_array().expect("matches");
        let shown = matches
            .iter()
            .filter(|found| found["path"] == "src/file0.rs");
        let shown = shown.map(|found| found["excerpt"].as_str().expect("an excerpt"));
        let shown = shown.collect::<Vec<_>>();
        assert!(
            !shown.is_empty()
                && shown
                    .iter()
                    .all(|line| line.contains(&format!("needle_{number}"))),
            "search_hybrid shows a line from before the edit {when}: {shown:?}"
        );
    };
    let index = || {
        let run = std::process::Command::new(env!("CARGO_BIN_EXE_frigg"))
            .args(["index", "--semantic-runtime-enabled", "false"])
            .arg("--workspace-root")
            .arg(&root)
            .output()
            .expect("run frigg index");
        assert!(run.status.success(), "{run:?}");
    };
    edit_keeping_size_and_date(9);
    expect_edit(9, "while the index is out of date").await;
    index();
    expect_edit(9, "after an index run").await;
    edit_keeping_size_and_date(8);
    index();
    expect_edit(8, "that an index run saw first").await;

    client.cancel().await.expect("client should cancel");
    std::fs::remove_dir_all(root).expect("remove fixture");
}

/// The fake generator runs until the test creates `finish`, or for 20 seconds, so the first answers
/// can only come from a server that does not wait for it.
#[cfg(unix)]
#[tokio::test]
async fn workspace_answers_while_precise_data_is_generated_and_says_so() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let root = std::env::temp_dir().join(format!("frigg-generating-{}", uuid::Uuid::now_v7()));
    let tools = root.join("node_modules/.bin");
    std::fs::create_dir_all(&tools).expect("fixture tool directory");
    std::fs::create_dir(root.join(".git")).expect("fixture repository marker");
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"demo\"\n").expect("manifest");
    std::fs::write(root.join("app.py"), "def alpha():\n    return 1\n").expect("fixture source");
    let finish = root.join("node_modules/finish");
    let generator = format!(
        "#!/bin/sh\n\
         case \"$1 $2\" in --version*) echo 'scip-python 0.6.6'; exit;; *--help) exit;; esac\n\
         for i in $(seq 200); do [ -e '{}' ] && break; sleep 0.1; done\n\
         : > \"$6\"\n",
        finish.display()
    );
    let script = tools.join("scip-python");
    std::fs::write(&script, generator).expect("fake generator");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("executable");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![root.clone()]).expect("fixture configuration"),
    );
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let service = server.serve(server_transport).await.expect("server starts");
        service.waiting().await
    });
    let client = ().serve(client_transport).await.expect("client starts");
    let workspace = async || {
        let arguments = json!({ "path": root }).as_object().expect("object").clone();
        let request = CallToolRequestParams::new("workspace").with_arguments(arguments);
        let result = client.call_tool(request).await.expect("the call succeeds");
        result.structured_content.expect("an answer")
    };

    let started = Instant::now();
    for call in ["first", "second"] {
        let answer = workspace().await;
        assert_eq!(answer["recommended_action"], "ready", "{call}: {answer}");
        let hint = answer["precise_hint"].as_str().unwrap_or_default();
        assert!(hint.contains("still being generated"), "{call}: {answer}");
    }
    let waited = started.elapsed();
    assert!(
        waited < Duration::from_secs(8),
        "waited {waited:?} for the generator"
    );

    std::fs::write(&finish, "").expect("let the generator finish");
    while workspace().await.get("precise_hint").is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the hint stays"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(root.join(".frigg/scip/python.scip").exists());

    client.cancel().await.expect("client should cancel");
    std::fs::remove_dir_all(root).expect("remove fixture");
}

/// The fake provider holds back the vectors of the source file until the test opens the gate.
#[tokio::test]
async fn workspace_answers_before_the_embeddings_and_search_uses_them_once_they_exist() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let provider = {
        let gate = Arc::clone(&gate);
        axum::routing::post(async move |axum::Json(request): axum::Json<Value>| {
            let texts = request["input"].as_array().map_or(1, Vec::len);
            if request.to_string().contains("return 1") {
                let _opened = gate.acquire().await;
            }
            let vectors = (0..texts).map(|index| json!({ "index": index, "embedding": [0.5] }));
            axum::Json(json!({ "data": vectors.collect::<Vec<_>>() }))
        })
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback port");
    let address = listener.local_addr().expect("address");
    let serving = tokio::spawn(async move {
        let router = axum::Router::new().route("/v1/embeddings", provider);
        axum::serve(listener, router).await.expect("serve vectors");
    });

    let root = std::env::temp_dir().join(format!("frigg-embedding-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(root.join(".git")).expect("fixture repository marker");
    std::fs::write(
        root.join("app.rs"),
        "fn alpha() -> u8 {\n    return 1;\n}\n",
    )
    .expect("fixture source");
    let mut config =
        FriggConfig::from_workspace_roots(vec![root.clone()]).expect("fixture configuration");
    config.semantic_runtime = SemanticRuntimeConfig {
        enabled: true,
        provider: Some(SemanticRuntimeProvider::OpenAiCompat),
        model: Some("test-model".to_owned()),
        openai_compat_endpoint: Some(format!("http://{address}/v1/embeddings")),
        ..SemanticRuntimeConfig::default()
    };
    let credentials = SemanticRuntimeCredentials {
        openai_compat_api_key: Some("test-key".to_owned()),
        ..SemanticRuntimeCredentials::default()
    };
    let server = FriggMcpServer::new_with_semantic_runtime_credentials(config, credentials);
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let service = server.serve(server_transport).await.expect("server starts");
        service.waiting().await
    });
    let client = ().serve(client_transport).await.expect("client starts");
    let call = async |tool: &'static str, arguments: Value| {
        let arguments = arguments.as_object().expect("an object").clone();
        let request = CallToolRequestParams::new(tool).with_arguments(arguments);
        let result = client.call_tool(request).await.expect("the call succeeds");
        result.structured_content.expect("an answer")
    };
    let search = async || {
        let arguments = json!({ "query": "alpha", "response_mode": "full" });
        call("search_hybrid", arguments).await
    };

    let started = Instant::now();
    for attempt in ["first", "second"] {
        let answer = call("workspace", json!({ "path": root })).await;
        assert_eq!(answer["recommended_action"], "ready", "{attempt}: {answer}");
        assert_eq!(answer.get("index_hint"), None, "{attempt}: {answer}");
        let hint = answer["semantic_hint"].as_str().unwrap_or_default();
        assert!(hint.contains("still being created"), "{attempt}: {answer}");
    }
    let answer = search().await;
    assert_eq!(answer["matches"][0]["path"], "app.rs", "{answer}");
    assert_eq!(
        answer["metadata"]["semantic_status"], "unavailable",
        "{answer}"
    );
    let waited = started.elapsed();
    assert!(
        waited < Duration::from_secs(8),
        "waited {waited:?} for the embeddings"
    );

    gate.add_permits(tokio::sync::Semaphore::MAX_PERMITS);
    while search().await["metadata"]["semantic_status"] != "ok" {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the embeddings are not used"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let answer = call("workspace", json!({})).await;
    assert_eq!(answer.get("semantic_hint"), None, "{answer}");

    client.cancel().await.expect("client should cancel");
    serving.abort();
    std::fs::remove_dir_all(root).expect("remove fixture");
}

/// Frigg writes nothing into a repository that nobody asked it to index, so an answer that lacks
/// results has to name the call that indexes it.
#[tokio::test]
async fn answers_without_an_index_propose_the_call_that_writes_one() {
    let root = std::env::temp_dir().join(format!("frigg-unindexed-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(root.join(".git")).expect("fixture repository marker");
    std::fs::write(
        root.join("app.rs"),
        "fn alpha() {}\nfn beta() {\n    alpha();\n}\n",
    )
    .expect("fixture source");
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![root.clone()]).expect("fixture configuration"),
    );
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let service = server.serve(server_transport).await.expect("server starts");
        service.waiting().await
    });
    let client = ().serve(client_transport).await.expect("client starts");
    let call = async |tool: String, arguments: Value| {
        let arguments = arguments.as_object().expect("an object").clone();
        let request = CallToolRequestParams::new(tool).with_arguments(arguments);
        let result = client.call_tool(request).await.expect("the call succeeds");
        result.structured_content.expect("an answer")
    };
    let says_not_indexed = |answer: &Value| {
        let message = answer["message"].as_str().unwrap_or_default();
        message.contains("has no index")
    };
    let probe = |id, kind| json!({ "id": id, "kind": kind, "query": "alpha" });
    let lacking = [
        ("search_hybrid", json!({ "query": "alpha" })),
        (
            "search_batch",
            json!({ "probes": [probe("a", "hybrid"), probe("b", "text")] }),
        ),
        ("go_to_definition", json!({ "symbol": "alpha" })),
        ("find_references", json!({ "symbol": "alpha" })),
        ("incoming_calls", json!({ "symbol": "alpha" })),
        ("outgoing_calls", json!({ "symbol": "alpha" })),
        ("impact_bundle", json!({ "symbol": "alpha" })),
    ];
    let complete = [
        ("search_text", json!({ "query": "alpha" })),
        ("search_symbol", json!({ "query": "alpha" })),
        (
            "search_batch",
            json!({ "probes": [probe("a", "symbol"), probe("b", "text")] }),
        ),
    ];

    let mut proposed = Vec::new();
    for (tool, arguments) in &lacking {
        let answer = call((*tool).to_owned(), arguments.clone()).await;
        assert!(says_not_indexed(&answer), "{tool}: {answer}");
        let actions = answer["next_actions"].as_array().expect("next actions");
        let mut actions = actions
            .iter()
            .filter(|action| action["tool"] == "workspace");
        proposed.push(actions.next().expect("a call that indexes")["arguments"].clone());
        assert_eq!(actions.next(), None, "{tool}: {answer}");
    }
    for (tool, arguments) in &complete {
        let answer = call((*tool).to_owned(), arguments.clone()).await;
        assert!(!says_not_indexed(&answer), "{tool}: {answer}");
    }
    for tool in ["search_text", "search_symbol"] {
        let answer = call(tool.to_owned(), json!({ "query": "missing" })).await;
        let reason = &answer["zero_hit_reason"];
        assert_eq!(reason, "indexed_search_complete", "{tool}: {answer}");
    }
    let status = call("workspace".to_owned(), json!({})).await;
    let hint = status["gate_hint"].as_str().unwrap_or_default();
    assert!(hint.contains("`workspace` with the path"), "{status}");
    assert!(!root.join(".frigg").exists(), "nobody asked for an index");

    proposed.dedup();
    let [arguments] = proposed.as_slice() else {
        panic!("one call indexes the repository, got: {proposed:?}");
    };
    let status = call("workspace".to_owned(), arguments.clone()).await;
    assert_eq!(status["recommended_action"], "ready", "{status}");
    for (tool, arguments) in &lacking {
        let answer = call((*tool).to_owned(), arguments.clone()).await;
        assert!(!says_not_indexed(&answer), "{tool}: {answer}");
    }

    client.cancel().await.expect("client should cancel");
    std::fs::remove_dir_all(root).expect("remove fixture");
}

#[tokio::test]
async fn rmcp_clients_get_an_error_from_a_tool_that_panics_and_can_go_on() {
    for lifecycle in [
        ClientLifecycleMode::Initialize,
        ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            legacy_version: None,
        },
    ] {
        let config = FriggConfig::from_optional_workspace_roots(Vec::new())
            .expect("empty serving config must be valid");
        let server = FriggMcpServer::new(config);
        server.set_tool_call_display_sink(Some(std::sync::Arc::new(|_| panic!("no luck"))));
        let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
        let server_handle = tokio::spawn(server.clone().serve(server_transport));
        let client = ClientConfig::default()
            .serve_with_lifecycle(client_transport, lifecycle)
            .await
            .expect("client should connect");
        let call = || client.call_tool(CallToolRequestParams::new("workspace"));

        let answer = tokio::time::timeout(std::time::Duration::from_secs(20), call()).await;
        let error = answer.expect("the client gets an answer");
        let Err(ServiceError::McpError(error)) = error else {
            panic!("expected MCP error, got: {error:?}");
        };
        assert_eq!(error.code, ErrorCode::INTERNAL_ERROR, "{error:?}");
        assert_eq!(error.message, "workspace panicked: no luck");
        assert_eq!(structured_error_code(&error), Some("internal"));

        server.set_tool_call_display_sink(None);
        call().await.expect("the next call succeeds");
        client.cancel().await.expect("client should cancel");
        drop(server_handle);
    }
}

#[tokio::test]
async fn rmcp_resource_not_found_keeps_its_error_code_for_every_client() {
    // Version 2026-07-28 has another code, but `initialize` cannot negotiate it: a client that asks
    // for it there talks 2025-11-25.
    for requested in [ProtocolVersion::V_2025_11_25, ProtocolVersion::V_2026_07_28] {
        let (negotiated, error) = read_missing_policy_resource_error(requested.clone()).await;
        assert_eq!(negotiated, ProtocolVersion::V_2025_11_25, "{requested}");
        assert_eq!(error.code, ErrorCode::RESOURCE_NOT_FOUND, "{requested}");
        assert_eq!(
            structured_error_code(&error),
            Some("resource_not_found"),
            "{requested}"
        );
    }
}

/// Files of the skill in the repository that agents read, without those for plugins and hosts.
fn skill_files_in_repository() -> BTreeMap<String, Vec<u8>> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../skills/frigg-first-code-search");
    std::fs::read_dir(root.join("references"))
        .expect("skill has references")
        .map(|entry| entry.expect("read references").path())
        .chain([root.join("SKILL.md")])
        .map(|path| {
            let name = path.strip_prefix(&root).expect("file of the skill");
            let name = name.to_str().expect("name is text").replace('\\', "/");
            (name, std::fs::read(path).expect("read skill file"))
        })
        .collect()
}

#[tokio::test]
async fn rmcp_clients_get_the_skill_of_the_repository() {
    const SKILL_ROOT: &str = "skill://frigg-first-code-search/";
    let expected = skill_files_in_repository();
    for mode in [
        ClientLifecycleMode::Initialize,
        ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        },
    ] {
        let config = FriggConfig::from_optional_workspace_roots(Vec::new()).expect("valid config");
        let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
        let server_handle = tokio::spawn(FriggMcpServer::new(config).serve(server_transport));
        let client = ClientConfig::default()
            .serve_with_lifecycle(client_transport, mode)
            .await
            .expect("client should connect");

        let skills = client.list_all_skills().await.expect("skills should list");
        let [skill] = skills.as_slice() else {
            panic!("expected one skill, got {skills:?}");
        };
        let uri = format!("{SKILL_ROOT}SKILL.md");
        assert_eq!(skill.uri, uri);
        let found = client.get_skill(GetSkillRequestParams::new(uri)).await;
        assert_eq!(found.expect("skill should be found").skill, *skill);

        let SkillResources::Files(manifest) = &skill.resources else {
            panic!("the files of the skill never change while Frigg runs");
        };
        let mut served = BTreeMap::new();
        for file in manifest {
            let read = client
                .read_resource(ReadResourceRequestParams::new(&file.uri))
                .await
                .expect("skill file should be read");
            let ResourceContents::TextResourceContents { text, .. } = &read.contents[0] else {
                panic!("{} should be text", file.uri);
            };
            let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
            let digest = digest.as_ref().iter().map(|byte| format!("{byte:02x}"));
            let digest = format!("sha256:{}", digest.collect::<String>());
            assert_eq!(
                *file,
                SkillResource::new(&file.uri, digest, text.len() as u64)
            );
            let name = file
                .uri
                .strip_prefix(SKILL_ROOT)
                .expect("file of the skill");
            served.insert(name.to_owned(), text.clone().into_bytes());
        }
        assert!(
            served == expected,
            "crates/cli/assets/skill differs from skills/frigg-first-code-search. Copy SKILL.md \
             and references/ there, and list a new file in crates/cli/src/mcp/skill.rs"
        );

        let skill_md = String::from_utf8(served["SKILL.md"].clone()).expect("skill is text");
        let frontmatter = skill_md
            .split("---\n")
            .nth(1)
            .expect("skill has frontmatter");
        let fields = serde_json::to_value(&skill.frontmatter).expect("frontmatter is JSON");
        let fields = fields.as_object().expect("frontmatter has fields");
        assert_eq!(frontmatter.lines().count(), fields.len());
        for (key, value) in fields {
            assert!(frontmatter.contains(&format!("{key}: {value}\n")), "{key}");
        }

        client.cancel().await.expect("client should cancel");
        server_handle
            .await
            .expect("server task should join")
            .expect("server should start");
    }
}

#[tokio::test]
async fn rmcp_client_of_2026_07_28_keeps_its_default_repository_over_stdio() {
    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("frigg-rmcp-protocol-{}", uuid::Uuid::now_v7()));
    let roots = ["first", "second"].map(|name| {
        let root = directory.join(name);
        std::fs::create_dir_all(root.join(".git")).expect("create repository");
        std::fs::write(root.join("name.txt"), name).expect("write file");
        root
    });
    let config = FriggConfig::from_workspace_roots(roots.to_vec()).expect("roots are valid");
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    let server_handle = tokio::spawn(FriggMcpServer::new(config).serve(server_transport));

    let client = ClientConfig::default()
        .serve_with_lifecycle(
            client_transport,
            ClientLifecycleMode::Auto {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                legacy_version: None,
            },
        )
        .await
        .expect("server should offer the version");
    let negotiated = client
        .peer_info()
        .expect("discovery should describe the server")
        .protocol_version
        .clone();
    assert_eq!(negotiated, ProtocolVersion::V_2026_07_28);
    let tools = client.list_all_tools().await.expect("tools should list");
    assert!(tools.is_sorted_by_key(|tool| tool.name.clone()));

    // Two repositories are open, but one process serves one client, which has chosen one of them.
    for root in &roots {
        for (tool, arguments) in [
            ("workspace", json!({ "path": root })),
            ("read_file", json!({ "path": "name.txt" })),
        ] {
            let arguments = arguments.as_object().expect("arguments").clone();
            let result = client
                .call_tool(CallToolRequestParams::new(tool).with_arguments(arguments))
                .await
                .expect("tool should answer");
            let answer = serde_json::to_string(&result.content).expect("answer is JSON");
            let name = root.file_name().and_then(|name| name.to_str());
            assert!(answer.contains(name.expect("name")), "{tool}: {answer}");
        }
    }

    let missing_resource = client
        .read_resource(ReadResourceRequestParams::new(MISSING_POLICY_RESOURCE_URI))
        .await
        .expect_err("resource does not exist");
    let missing_file = json!({"path": "missing.txt"});
    let missing_file = missing_file.as_object().expect("arguments").clone();
    let missing_file = client
        .call_tool(CallToolRequestParams::new("read_file").with_arguments(missing_file))
        .await
        .expect_err("file does not exist");
    for error in [missing_resource, missing_file] {
        let ServiceError::McpError(error) = error else {
            panic!("expected MCP error, got: {error:?}");
        };
        assert_eq!(error.code, ErrorCode::INVALID_PARAMS, "{error:?}");
        assert_eq!(structured_error_code(&error), Some("resource_not_found"));
    }

    client.cancel().await.expect("client should cancel");
    server_handle
        .await
        .expect("server task should join")
        .expect("server should answer discovery over duplex transport");
    let _ = std::fs::remove_dir_all(directory);
}

async fn read_missing_policy_resource_error(
    protocol_version: ProtocolVersion,
) -> (ProtocolVersion, ErrorData) {
    let config = FriggConfig::from_optional_workspace_roots(Vec::new())
        .expect("empty serving config must be valid");
    let server = FriggMcpServer::new(config);
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);

    let server_handle = tokio::spawn(async move {
        let service = server
            .serve(server_transport)
            .await
            .expect("server should initialize over duplex transport");
        service
            .waiting()
            .await
            .expect("server service should finish cleanly");
    });

    let client = VersionedClient { protocol_version }
        .serve(client_transport)
        .await
        .expect("client should initialize over duplex transport");
    let negotiated = client
        .peer_info()
        .expect("initialize should describe the server")
        .protocol_version
        .clone();

    let error = client
        .read_resource(ReadResourceRequestParams::new(MISSING_POLICY_RESOURCE_URI))
        .await
        .expect_err("missing policy resource should error");

    client.cancel().await.expect("client should cancel");
    server_handle.await.expect("server task should join");

    match error {
        ServiceError::McpError(data) => (negotiated, data),
        other => panic!("expected MCP error for missing policy resource, got: {other:?}"),
    }
}

fn tool_named<'a>(tools: &'a [Tool], name: &str) -> &'a Tool {
    tools
        .iter()
        .find(|tool| tool.name == name)
        .unwrap_or_else(|| panic!("tools/list should expose `{name}`"))
}

fn assert_schema_object(schema: &serde_json::Map<String, Value>, label: &str) {
    assert_eq!(
        schema.get("type"),
        Some(&Value::String("object".to_owned())),
        "{label} should be an object schema"
    );
}

fn assert_tools_list_descriptions_are_concise(tools: &[Tool]) {
    for tool in tools {
        let description = tool.description.as_deref().unwrap_or("");
        assert!(
            description.chars().count() <= MAX_TOOL_DESCRIPTION_CHARS,
            "tool `{}` description is too long: {description}",
            tool.name
        );

        assert_schema_descriptions_are_concise(
            &Value::Object(tool.input_schema.as_ref().clone()),
            &format!("{} inputSchema", tool.name),
        );
        if let Some(output_schema) = &tool.output_schema {
            assert_schema_descriptions_are_concise(
                &Value::Object(output_schema.as_ref().clone()),
                &format!("{} outputSchema", tool.name),
            );
        }
    }
}

/// Keep the public `tools/list` contract aligned with the canonical completeness envelope.
/// This covers the schema projection, the v2 continuation input surface, and the concise
/// descriptions agents receive before issuing a bounded collection request.
fn assert_collection_contracts_are_discoverable(tools: &[Tool]) {
    const PAGED_COLLECTIONS: &[&str] = &[
        "list_files",
        "explore",
        "search_text",
        "search_symbol",
        "search_batch",
        "find_references",
        "go_to_definition",
        "find_declarations",
        "find_implementations",
        "incoming_calls",
        "outgoing_calls",
        "document_symbols",
        "search_structural",
    ];
    const COMPLETENESS_OUTPUTS: &[(&str, &[&str])] = &[
        ("list_files", &["completeness"]),
        ("explore", &["completeness"]),
        ("search_text", &["completeness"]),
        ("search_hybrid", &["completeness"]),
        ("search_symbol", &["completeness"]),
        ("search_batch", &["completeness"]),
        ("find_references", &["completeness"]),
        ("go_to_definition", &["completeness"]),
        ("find_declarations", &["completeness"]),
        ("find_implementations", &["completeness"]),
        ("incoming_calls", &["completeness"]),
        ("outgoing_calls", &["completeness"]),
        ("document_symbols", &["completeness"]),
        (
            "inspect_syntax_tree",
            &["ancestors_completeness", "children_completeness"],
        ),
        ("search_structural", &["completeness"]),
        (
            "impact_bundle",
            &[
                "symbols_completeness",
                "references_completeness",
                "incoming_calls_completeness",
                "completeness",
            ],
        ),
    ];

    for tool_name in PAGED_COLLECTIONS {
        let tool = tool_named(tools, tool_name);
        let input_properties =
            schema_properties(&tool.input_schema, &format!("{tool_name} inputSchema"));
        assert!(
            input_properties.contains_key("continuation"),
            "{tool_name} must expose the canonical v2 continuation input"
        );
        let description = tool.description.as_deref().unwrap_or("");
        assert!(
            description.contains("completeness") && description.contains("continuation"),
            "{tool_name} description must name canonical completeness and continuation behavior: {description}"
        );
    }

    for (tool_name, required_properties) in COMPLETENESS_OUTPUTS {
        let tool = tool_named(tools, tool_name);
        let output_schema = tool
            .output_schema
            .as_ref()
            .unwrap_or_else(|| panic!("{tool_name} should publish an outputSchema"));
        let output_properties =
            schema_properties(output_schema, &format!("{tool_name} outputSchema"));
        for property in *required_properties {
            assert!(
                output_properties.contains_key(*property),
                "{tool_name} outputSchema must expose `{property}`"
            );
        }
    }

    let batch = tool_named(tools, "search_batch");
    let batch_input = schema_properties(&batch.input_schema, "search_batch inputSchema");
    assert!(
        !batch_input.contains_key("merge"),
        "search_batch must not advertise its compatibility-only legacy merge input"
    );
    let batch_output = batch
        .output_schema
        .as_ref()
        .expect("search_batch should publish an outputSchema");
    let batch_output_properties = schema_properties(batch_output, "search_batch outputSchema");
    for field in [
        "merge_strategy",
        "merge_algorithm_version",
        "matches",
        "probe_summary",
    ] {
        assert!(
            batch_output_properties.contains_key(field),
            "search_batch outputSchema must expose fixed-RRF `{field}` evidence"
        );
    }

    let impact = tool_named(tools, "impact_bundle");
    let impact_input = schema_properties(&impact.input_schema, "impact_bundle inputSchema");
    for field in ["target", "include_test_mentions"] {
        assert!(
            impact_input.contains_key(field),
            "impact_bundle inputSchema must expose `{field}`"
        );
    }
    let impact_output = impact
        .output_schema
        .as_ref()
        .expect("impact_bundle should publish an outputSchema");
    let impact_output_properties = schema_properties(impact_output, "impact_bundle outputSchema");
    for field in ["target_selection", "sections", "proof_targets"] {
        assert!(
            impact_output_properties.contains_key(field),
            "impact_bundle outputSchema must expose `{field}`"
        );
    }

    let hybrid_description = tool_named(tools, "search_hybrid")
        .description
        .as_deref()
        .unwrap_or("");
    assert!(
        hybrid_description.contains("incomplete")
            && hybrid_description.contains("non-exhaustive")
            && hybrid_description.contains("continuation"),
        "search_hybrid description must not overclaim exhaustive continuation coverage: {hybrid_description}"
    );

    for tool_name in ["inspect_syntax_tree", "impact_bundle", "search_batch"] {
        let description = tool_named(tools, tool_name)
            .description
            .as_deref()
            .unwrap_or("");
        assert!(
            description.contains("completeness"),
            "{tool_name} description must disclose bounded collection completeness: {description}"
        );
    }
}

fn schema_properties<'a>(
    schema: &'a serde_json::Map<String, Value>,
    label: &str,
) -> &'a serde_json::Map<String, Value> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or_else(|| panic!("{label} should define object properties"))
}

fn schema_contains_key(value: &Value, key: &str) -> bool {
    match value {
        Value::Object(object) => {
            object.contains_key(key) || object.values().any(|child| schema_contains_key(child, key))
        }
        Value::Array(values) => values.iter().any(|child| schema_contains_key(child, key)),
        _ => false,
    }
}

fn assert_schema_descriptions_are_concise(value: &Value, label: &str) {
    match value {
        Value::Object(map) => {
            if let Some(description) = map.get("description").and_then(Value::as_str) {
                assert!(
                    description.chars().count() <= MAX_SCHEMA_DESCRIPTION_CHARS,
                    "{label} has an overlong schema description: {description}"
                );
            }
            for (key, child) in map {
                assert_schema_descriptions_are_concise(child, &format!("{label}.{key}"));
            }
        }
        Value::Array(values) => {
            for (index, child) in values.iter().enumerate() {
                assert_schema_descriptions_are_concise(child, &format!("{label}[{index}]"));
            }
        }
        _ => {}
    }
}

fn structured_error_code(error: &ErrorData) -> Option<&str> {
    error.data.as_ref()?.get("error_code")?.as_str()
}
