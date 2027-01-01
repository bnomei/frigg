//! MCP file access, text and hybrid ranking, and `explore` result contracts.

use super::*;
use frigg::mcp::types::{ExploreResponse, ReadFileResponse, ReadMatchResponse};

#[tokio::test]
async fn core_list_files_auto_adopts_single_known_repo_and_filters_paths() {
    let workspace_root = fresh_fixture_root("tool-handlers-core-list-files");
    let repository_id = stable_public_repository_id_for_root(&workspace_root);
    let config = FriggConfig::from_workspace_roots(vec![workspace_root])
        .expect("fixture root must produce valid config");
    let server = FriggMcpServer::new(config);

    let response = server
        .list_files(Parameters(ListFilesParams {
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            glob: None,
            language: None,
            path_class: None,
            include_hidden: None,
            limit: Some(10),
            resume_from: None,
            continuation: None,
        }))
        .await
        .expect("list_files should auto-adopt the only known repository")
        .0;
    let paths = response
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect::<Vec<_>>();

    assert_eq!(response.total_files, 2);
    assert!(!response.truncated);
    assert_eq!(paths, vec!["src/lib.rs", "src/nested/data.txt"]);
    assert!(
        response
            .files
            .iter()
            .all(|file| file.repository_id == repository_id),
        "list_files should return canonical public repository ids"
    );

    let current = server
        .workspace_current(Parameters(WorkspaceCurrentParams {}))
        .await
        .expect("workspace_current should succeed after auto-adopt")
        .0;
    assert_eq!(
        current
            .repository
            .expect("auto-adopted repository should become current")
            .repository_id,
        repository_id
    );
}

#[tokio::test]
async fn core_list_files_v2_continuation_rejects_mixed_cursor_forms() {
    let workspace_root = fresh_fixture_root("tool-handlers-core-list-files-v2");
    let config = FriggConfig::from_workspace_roots(vec![workspace_root])
        .expect("fixture root must produce valid config");
    let server = FriggMcpServer::new(config);
    let first = server
        .list_files(Parameters(ListFilesParams {
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            glob: None,
            language: None,
            path_class: None,
            include_hidden: None,
            limit: Some(1),
            resume_from: None,
            continuation: None,
        }))
        .await
        .expect("first list_files page should succeed")
        .0;
    assert_eq!(first.completeness.total, Some(2));
    assert!(first.completeness.truncated);

    let second = server
        .list_files(Parameters(ListFilesParams {
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            glob: None,
            language: None,
            path_class: None,
            include_hidden: None,
            limit: Some(1),
            resume_from: None,
            continuation: first.completeness.continuation.clone(),
        }))
        .await
        .expect("v2 list_files page should succeed")
        .0;
    assert_eq!(second.files.len(), 1);
    assert!(second.completeness.complete);
    assert!(!second.completeness.truncated);
    assert!(second.completeness.continuation.is_none());

    let error = match server
        .list_files(Parameters(ListFilesParams {
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            glob: None,
            language: None,
            path_class: None,
            include_hidden: None,
            limit: Some(1),
            resume_from: first.resume_from,
            continuation: first.completeness.continuation,
        }))
        .await
    {
        Ok(_) => panic!("mixed list_files cursors must fail"),
        Err(error) => error,
    };
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(
        error.message,
        "Use either legacy resume_from or v2 continuation, not both."
    );
}

#[tokio::test]
async fn core_list_files_v2_continuation_rejects_live_manifest_mutation() {
    let workspace_root = fresh_fixture_root("tool-handlers-core-list-files-v2-mutation");
    let config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("fixture root must produce valid config");
    let server = FriggMcpServer::new(config);
    let first = server
        .list_files(Parameters(ListFilesParams {
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            glob: None,
            language: None,
            path_class: None,
            include_hidden: None,
            limit: Some(1),
            resume_from: None,
            continuation: None,
        }))
        .await
        .expect("first list_files page should succeed")
        .0;
    let continuation = first
        .completeness
        .continuation
        .clone()
        .expect("truncated page must issue a snapshot-bound continuation");

    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn changed_between_list_files_pages() {}\n",
    )
    .expect("fixture mutation should succeed");

    let error = match server
        .list_files(Parameters(ListFilesParams {
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            glob: None,
            language: None,
            path_class: None,
            include_hidden: None,
            limit: Some(1),
            resume_from: None,
            continuation: Some(continuation),
        }))
        .await
    {
        Ok(_) => panic!("a changed live manifest must invalidate the continuation"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(
        error_data_field(&error, "continuation")
            .get("code")
            .and_then(|value| value.as_str()),
        Some("STALE_CONTINUATION")
    );
}

#[tokio::test]
async fn core_read_file_returns_typed_not_found_error() {
    let server = server_for_fixture().await;
    let error = match server
        .read_file(Parameters(ReadFileParams {
            path: "missing-file.txt".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: None,
            start_line: None,
            end_line: None,
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
    {
        Ok(_) => panic!("missing file should return typed error"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::RESOURCE_NOT_FOUND);
    assert_eq!(error_code_tag(&error), Some("resource_not_found"));
    assert_eq!(retryable_tag(&error), Some(false));
}

#[tokio::test]
async fn core_read_file_returns_repository_relative_canonical_path() {
    let workspace_root = fresh_fixture_root("tool-handlers-core-read-file");
    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;
    let absolute_path = workspace_root.join("src/lib.rs");
    let absolute_response = server
        .read_file(Parameters(ReadFileParams {
            path: absolute_path.display().to_string(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: None,
            start_line: None,
            end_line: None,
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
        }))
        .await
        .map(structured_tool_result::<ReadFileResponse>)
        .expect("absolute read_file path under workspace root should resolve");
    assert_eq!(absolute_response.repository_id, repository_id);
    assert_eq!(absolute_response.path, "src/lib.rs");
    assert!(
        !Path::new(&absolute_response.path).is_absolute(),
        "read_file path contract must be repository-relative"
    );

    let relative_response = server
        .read_file(Parameters(ReadFileParams {
            path: "./src/../src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: None,
            start_line: None,
            end_line: None,
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
        }))
        .await
        .map(structured_tool_result::<ReadFileResponse>)
        .expect("relative read_file path under workspace root should resolve");
    assert_eq!(
        relative_response.repository_id,
        public_repository_id(&server).await
    );
    assert_eq!(relative_response.path, "src/lib.rs");
    assert_eq!(relative_response.path, absolute_response.path);
}

#[tokio::test]
async fn core_read_file_supports_line_range_slicing() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let response = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(128),
            start_line: Some(2),
            end_line: Some(2),
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
        }))
        .await
        .map(structured_tool_result::<ReadFileResponse>)
        .expect("line-range slice should succeed");

    assert_eq!(response.repository_id, repository_id);
    assert_eq!(response.path, "src/lib.rs");
    assert_eq!(response.content, "    \"hello from fixture\"");
    assert_eq!(response.bytes, response.content.len());
    assert_eq!(response.start_line, Some(2));
    assert_eq!(response.end_line, Some(2));
}

#[tokio::test]
async fn core_read_file_citation_mode_emits_line_pipe_content() {
    let server = server_for_fixture().await;
    let result = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(256),
            start_line: Some(1),
            end_line: Some(2),
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Citation),
            include_context_efficiency: None,
        }))
        .await
        .expect("citation-mode read_file should succeed");

    assert!(
        result.structured_content.is_none(),
        "citation-mode read_file must not include structured_content"
    );
    let text = tool_result_text(&result);
    assert!(
        text.starts_with("1|"),
        "citation mode should prefix first line: {text:?}"
    );
    assert!(
        text.contains("2|"),
        "citation mode should include second line prefix: {text:?}"
    );
    assert!(
        !text.contains("path:"),
        "citation mode should not prepend path headers"
    );
}

#[tokio::test]
async fn core_read_match_content_parity_with_equivalent_read_file_window() {
    let server = server_for_fixture().await;
    let search = server
        .search_text(Parameters(SearchTextParams {
            query: "hello from fixture".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some("^src/".to_owned()),
            limit: Some(5),
            ..Default::default()
        }))
        .await
        .expect("search_text should find fixture string")
        .0;
    let hit = search
        .matches
        .first()
        .expect("search should return at least one match");
    let result_handle = search
        .result_handle
        .clone()
        .expect("search should return result_handle");
    let match_id = hit
        .match_id
        .clone()
        .expect("search match should expose match_id");
    for (before, after) in [(33, 0), (0, 50)] {
        let error = server
            .read_match(Parameters(ReadMatchParams {
                result_handle: result_handle.clone(),
                match_id: match_id.clone(),
                before: Some(before),
                after: Some(after),
                presentation_mode: Some(ReadPresentationMode::Json),
                include_context_efficiency: None,
                origin: None,
            }))
            .await
            .expect_err("oversized windows must not silently lose lines");
        assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
        assert!(error.message.contains("read_file"));
    }
    let before = 0usize;
    let after = 32usize;
    let line_start = hit.line.saturating_sub(before).max(1);
    let line_end = hit.line.saturating_add(after);

    let read_match: ReadMatchResponse = structured_tool_result(
        server
            .read_match(Parameters(ReadMatchParams {
                result_handle: result_handle.clone(),
                match_id: match_id.clone(),
                before: Some(before),
                after: Some(after),
                presentation_mode: Some(ReadPresentationMode::Json),
                include_context_efficiency: None,
                origin: None,
            }))
            .await
            .expect("read_match should reopen search hit"),
    );
    let read_file: ReadFileResponse = structured_tool_result(
        server
            .read_file(Parameters(ReadFileParams {
                path: hit.path.clone(),
                repository_id: Some(hit.repository_id.clone()),
                max_bytes: None,
                start_line: Some(line_start),
                end_line: Some(line_end),
                line_count: None,
                presentation_mode: Some(ReadPresentationMode::Json),
                include_context_efficiency: None,
            }))
            .await
            .expect("equivalent read_file window should succeed"),
    );

    assert_eq!(read_match.content, read_file.content);
    assert_eq!(read_match.bytes, read_file.bytes);
    assert_eq!(
        read_match.start_line,
        read_file.start_line.unwrap_or(line_start)
    );
    assert_eq!(read_match.end_line, read_file.end_line.unwrap_or(line_end));
    assert_eq!(read_match.path, read_file.path);
}

#[tokio::test]
async fn core_read_file_defaults_to_text_first_output() {
    let server = server_for_fixture().await;
    let result = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(128),
            start_line: Some(2),
            end_line: Some(2),
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect("default read_file should succeed");

    assert!(
        result.structured_content.is_none(),
        "text-mode read_file must not include structured_content because some clients hide content[] when structuredContent is present"
    );
    let text = tool_result_text(&result);
    assert_eq!(text, "    \"hello from fixture\"");
    assert!(
        !text.contains("path:") && !text.contains("line_window:"),
        "text-mode read_file should return only file content"
    );
}

#[tokio::test]
async fn core_read_surfaces_include_context_efficiency_only_in_json_mode() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;

    let default_read = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(128),
            start_line: Some(2),
            end_line: Some(2),
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect("default read_file should succeed");
    assert!(
        default_read.structured_content.is_none(),
        "text-mode read_file should not include structured metadata"
    );
    assert_eq!(
        tool_result_text(&default_read),
        "    \"hello from fixture\""
    );

    let text_context_error = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(128),
            start_line: Some(2),
            end_line: Some(2),
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: Some(true),
        }))
        .await
        .expect_err("context-efficiency read_file in text mode should fail");
    assert_eq!(text_context_error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&text_context_error), Some("invalid_params"));
    assert_eq!(
        text_context_error.message,
        "include_context_efficiency requires presentation_mode=json"
    );

    let requested_json: ReadFileResponse = structured_tool_result(
        server
            .read_file(Parameters(ReadFileParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                max_bytes: Some(128),
                start_line: Some(2),
                end_line: Some(2),
                line_count: None,
                presentation_mode: Some(ReadPresentationMode::Json),
                include_context_efficiency: Some(true),
            }))
            .await
            .expect("context-efficiency JSON read_file should succeed"),
    );
    let requested_json_context = requested_json
        .context_efficiency
        .expect("JSON read_file should include requested context-efficiency metadata");
    assert_eq!(requested_json_context.returned_unique_paths, Some(1));
    assert_eq!(
        requested_json_context.returned_source_bytes_estimate,
        Some(
            requested_json
                .bytes
                .try_into()
                .expect("read_file byte count should fit u64")
        )
    );

    let search = server
        .search_text(Parameters(SearchTextParams {
            query: "hello from fixture".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(10),
            ..Default::default()
        }))
        .await
        .expect("search_text should succeed")
        .0;
    let result_handle = search
        .result_handle
        .expect("search_text should return result handle");
    let match_id = search.matches[0]
        .match_id
        .clone()
        .expect("search_text match should carry match id");

    let read_match_text_context_error = server
        .read_match(Parameters(ReadMatchParams {
            result_handle: result_handle.clone(),
            match_id: match_id.clone(),
            before: None,
            after: None,
            presentation_mode: None,
            include_context_efficiency: Some(true),
            origin: None,
        }))
        .await
        .expect_err("context-efficiency read_match in text mode should fail");
    assert_eq!(
        read_match_text_context_error.code,
        ErrorCode::INVALID_PARAMS
    );
    assert_eq!(
        error_code_tag(&read_match_text_context_error),
        Some("invalid_params")
    );
    assert_eq!(
        read_match_text_context_error.message,
        "include_context_efficiency requires presentation_mode=json"
    );

    let read_match: ReadMatchResponse = structured_tool_result(
        server
            .read_match(Parameters(ReadMatchParams {
                result_handle,
                match_id,
                before: None,
                after: None,
                presentation_mode: Some(ReadPresentationMode::Json),
                include_context_efficiency: Some(true),
                origin: None,
            }))
            .await
            .expect("context-efficiency read_match should succeed"),
    );
    let read_match_context = read_match
        .context_efficiency
        .expect("read_match should include context-efficiency metadata");
    assert_eq!(read_match_context.returned_unique_paths, Some(1));
    assert_eq!(
        read_match_context.returned_source_bytes_estimate,
        Some(
            read_match
                .bytes
                .try_into()
                .expect("read_match byte count should fit u64")
        )
    );

    let explore_zoom_text_context_error = server
        .explore(Parameters(ExploreParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some(repository_id.clone()),
            operation: ExploreOperation::Zoom,
            query: None,
            pattern_type: None,
            anchor: Some(ExploreAnchor {
                start_line: 2,
                start_column: 5,
                end_line: 2,
                end_column: 25,
            }),
            context_lines: Some(1),
            max_matches: None,
            resume_from: None,
            continuation: None,
            presentation_mode: None,
            include_context_efficiency: Some(true),
        }))
        .await
        .expect_err("context-efficiency explore zoom in text mode should fail");
    assert_eq!(
        explore_zoom_text_context_error.code,
        ErrorCode::INVALID_PARAMS
    );
    assert_eq!(
        error_code_tag(&explore_zoom_text_context_error),
        Some("invalid_params")
    );
    assert_eq!(
        explore_zoom_text_context_error.message,
        "include_context_efficiency requires presentation_mode=json"
    );

    let explore_false: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(ExploreParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some(repository_id.clone()),
                operation: ExploreOperation::Probe,
                query: Some("hello".to_owned()),
                pattern_type: Some(SearchPatternType::Literal),
                anchor: None,
                context_lines: Some(1),
                max_matches: Some(5),
                resume_from: None,
                continuation: None,
                presentation_mode: None,
                include_context_efficiency: Some(false),
            }))
            .await
            .expect("explicit-false context-efficiency explore should succeed"),
    );
    assert!(
        explore_false.metadata.context_efficiency.is_none(),
        "explicit false explore should omit context-efficiency metadata"
    );

    let explore: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(ExploreParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some(repository_id),
                operation: ExploreOperation::Probe,
                query: Some("hello".to_owned()),
                pattern_type: Some(SearchPatternType::Literal),
                anchor: None,
                context_lines: Some(1),
                max_matches: Some(5),
                resume_from: None,
                continuation: None,
                presentation_mode: None,
                include_context_efficiency: Some(true),
            }))
            .await
            .expect("context-efficiency explore should succeed"),
    );
    let explore_context = explore
        .metadata
        .context_efficiency
        .expect("explore should include context-efficiency metadata");
    let returned_window_bytes = explore
        .matches
        .iter()
        .map(|matched| {
            u64::try_from(matched.window.bytes).expect("explore window bytes should fit u64")
        })
        .sum::<u64>();
    assert_eq!(explore_context.returned_unique_paths, Some(1));
    assert_eq!(
        explore_context.returned_source_bytes_estimate,
        Some(returned_window_bytes)
    );
}

#[tokio::test]
async fn core_read_file_line_range_can_bypass_full_file_size_limit() {
    let workspace_root = temp_workspace_root("read-file-line-range-max-bytes");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "abcdefghijklmnopqrstuvwxyz\nok\nabcdefghijklmnopqrstuvwxyz\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(8),
            start_line: Some(2),
            end_line: Some(2),
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
        }))
        .await
        .map(structured_tool_result::<ReadFileResponse>)
        .expect("line-range slice should apply max_bytes to returned slice content");

    assert_eq!(response.content, "ok");
    assert_eq!(response.bytes, 2);
    cleanup_workspace_root(&workspace_root);
}

// The request's `max_bytes` limits the slice; the server's `max_file_bytes` limits the source.
#[tokio::test]
async fn core_read_file_line_range_rejects_file_exceeding_max_file_bytes_before_read() {
    let workspace_root = temp_workspace_root("read-file-line-range-max-file-bytes");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "abcdefghijklmnopqrstuvwxyz\nok\nabcdefghijklmnopqrstuvwxyz\n",
    )
    .expect("failed to seed temporary fixture source");

    let server = server_for_workspace_root_with_max_file_bytes(&workspace_root, 8).await;
    let error = match server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: None,
            start_line: Some(2),
            end_line: Some(2),
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
        }))
        .await
    {
        Ok(_) => panic!("line-window read of an oversized file should be rejected before fs::read"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("max_file_bytes"))
            .and_then(|value| value.as_u64()),
        Some(8)
    );
    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_read_file_line_range_preserves_lossy_utf8_behavior() {
    let workspace_root = temp_workspace_root("read-file-line-range-lossy-utf8");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        b"alpha\nbeta \xFF\nomega\n".as_slice(),
    )
    .expect("failed to seed temporary fixture source");

    let server = server_for_workspace_root(&workspace_root).await;
    let response = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(64),
            start_line: Some(2),
            end_line: Some(2),
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
        }))
        .await
        .map(structured_tool_result::<ReadFileResponse>)
        .expect("lossy utf8 line-range slice should succeed");

    assert_eq!(response.content, "beta \u{fffd}");
    assert_eq!(response.bytes, response.content.len());
    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_read_file_rejects_invalid_line_range_payload() {
    let server = server_for_fixture().await;
    let error = match server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(128),
            start_line: Some(3),
            end_line: Some(2),
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
    {
        Ok(_) => panic!("invalid line range should be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error.message, "end_line must be greater than or equal to start_line",
        "invalid read_file line ranges should preserve the typed invalid_params message"
    );
}

#[tokio::test]
async fn core_search_text_literal_scoped_to_repository() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "hello from fixture".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(10),
            ..Default::default()
        }))
        .await
        .expect("literal search should succeed")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.total_matches, 1);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].path, "src/lib.rs");
}

#[tokio::test]
async fn search_text_basename_miss_does_not_blame_the_filter() {
    use frigg::mcp::types::{NextActionTarget, ZeroHitReason};

    let server = server_for_fixture().await;
    let params = SearchTextParams {
        query: "hello from fixture".to_owned(),
        glob: Some("*.rs".to_owned()),
        ..Default::default()
    };
    let hit = server
        .search_text(Parameters(params.clone()))
        .await
        .expect("nested hit")
        .0;
    assert_eq!(hit.matches[0].path, "src/lib.rs");
    let miss = server
        .search_text(Parameters(SearchTextParams {
            query: "hello from another fixture".to_owned(),
            ..params
        }))
        .await
        .expect("scoped miss")
        .0;
    assert_eq!(miss.completeness.total, Some(0));
    assert_eq!(
        miss.recovery.zero_hit_reason,
        Some(ZeroHitReason::IndexedSearchComplete)
    );
    assert!(miss.recovery.next_actions.iter().any(|action| matches!(
        &action.target, NextActionTarget::ListFiles(p) if p.glob.as_deref() == Some("*.rs")
    )));
    assert!(!miss.recovery.next_actions.iter().any(|action| matches!(
        &action.target, NextActionTarget::SearchText(p) if p.glob.is_some()
    )));
}

#[tokio::test]
async fn search_text_recovery_keeps_hidden_workflows_visible_when_widening_paths() {
    use frigg::mcp::types::NextActionTarget;

    let root = fresh_fixture_root("search-text-hidden-recovery");
    let workflows = root.join(".github/workflows");
    fs::create_dir_all(&workflows).expect("create workflows");
    fs::write(workflows.join("ci.yml"), "name: Unit and golden tests\n").expect("write CI");
    fs::write(workflows.join("differential.yml"), "name: Differential\n").expect("write diff");
    let server = server_for_workspace_root(&root).await;
    let hidden = SearchTextParams {
        query: "unit".to_owned(),
        glob: Some("**/.github/workflows/**/*.yml".to_owned()),
        ignore_case: Some(true),
        ..Default::default()
    };
    let miss = server
        .search_text(Parameters(hidden.clone()))
        .await
        .expect("default scope")
        .0;
    assert_eq!(miss.total_matches, 0);
    let NextActionTarget::SearchText(retry) = &miss.recovery.next_actions[0].target else {
        panic!("expected a hidden-file retry");
    };
    assert_eq!(retry.glob, hidden.glob);
    assert_eq!(retry.include_hidden, Some(true));
    let hits = server
        .search_text(Parameters(retry.clone()))
        .await
        .expect("hidden retry")
        .0;
    assert_eq!(hits.matches[0].path, ".github/workflows/ci.yml");
    let miss = server
        .search_text(Parameters(SearchTextParams {
            query: "unit|gold".to_owned(),
            pattern_type: Some(SearchPatternType::Regex),
            ignore_case: Some(true),
            word: Some(true),
            include_hidden: Some(true),
            path_regex: Some(r"^\.github/workflows/differential\.yml$".to_owned()),
            ..Default::default()
        }))
        .await
        .expect("scoped text search")
        .0;
    assert_eq!(miss.total_matches, 0);
    assert_eq!(
        miss.recovery.scope.expect("scope").include_hidden,
        Some(true)
    );
    let mut wider = None;
    let mut has_listing = false;
    for action in miss.recovery.next_actions {
        match action.target {
            NextActionTarget::SearchText(params) => {
                assert_eq!(params.include_hidden, Some(true));
                assert_eq!(params.pattern_type, Some(SearchPatternType::Regex));
                assert_eq!(params.ignore_case, Some(true));
                assert_eq!(params.word, Some(true));
                if params.path_regex.as_deref() == Some(r"^\.github/") {
                    wider = Some(params);
                }
            }
            NextActionTarget::ListFiles(params) => {
                assert_eq!(params.include_hidden, Some(true));
                has_listing = true;
            }
            _ => {}
        }
    }
    assert!(has_listing);
    let retry = server
        .search_text(Parameters(wider.expect("broader workflow search")))
        .await
        .expect("replay the suggested action")
        .0;
    assert_eq!(retry.total_matches, 1);
    assert_eq!(retry.matches[0].path, ".github/workflows/ci.yml");
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn core_search_text_regex_mode_executes_regex_search() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "hello\\s+from\\s+fixture".to_owned(),
            pattern_type: Some(SearchPatternType::Regex),
            repository_id: Some("repo-001".to_owned()),
            path_regex: None,
            limit: Some(10),
            ..Default::default()
        }))
        .await
        .expect("regex mode should execute search")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].path, "src/lib.rs");
}

#[tokio::test]
async fn core_search_text_rejects_empty_matching_regex_with_typed_invalid_params() {
    let server = server_for_fixture().await;
    let error = match server
        .search_text(Parameters(SearchTextParams {
            query: ".*".to_owned(),
            pattern_type: Some(SearchPatternType::Regex),
            repository_id: Some("repo-001".to_owned()),
            path_regex: None,
            limit: Some(10),
            ..Default::default()
        }))
        .await
    {
        Ok(_) => panic!("empty-matching query regex should be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error.message, "query regex must not match empty strings",
        "search_text should reject empty-matching regexes like explore"
    );
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("query"))
            .and_then(|value| value.as_str()),
        Some(".*")
    );
}

#[tokio::test]
async fn core_search_text_defaults_to_compact_and_supports_read_match_handles() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "hello from fixture".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(10),
            ..Default::default()
        }))
        .await
        .expect("compact search_text should succeed")
        .0;

    assert!(response.metadata.is_none());
    let handle = response
        .result_handle
        .clone()
        .expect("compact search_text should return a result handle");
    let match_id = response.matches[0]
        .match_id
        .clone()
        .expect("compact search_text matches should expose match ids");

    let opened = server
        .read_match(Parameters(ReadMatchParams {
            result_handle: handle,
            match_id,
            before: None,
            after: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
            origin: None,
        }))
        .await
        .map(structured_tool_result::<ReadMatchResponse>)
        .expect("read_match should reopen a search hit");

    assert_eq!(opened.repository_id, repository_id);
    assert_eq!(opened.path, "src/lib.rs");
    assert_eq!(opened.line, 2);
    assert_eq!(opened.column, Some(6));
    assert_eq!(opened.start_line, 1);
    assert!(opened.content.contains("pub fn greeting()"));
    assert!(opened.content.contains("\"hello from fixture\""));
}

#[tokio::test]
async fn search_text_keeps_archive_counts_and_offers_a_reopenable_source_search() {
    use frigg::mcp::types::NextActionTarget;

    let root = fresh_fixture_root("archive-search");
    fs::create_dir_all(root.join(".data")).expect("hidden files");
    fs::write(
        root.join(".data/image.tar"),
        b"header\0\nmode: old\nmode: old\n",
    )
    .expect("archive");
    fs::write(root.join(".data/settings.yml"), "mode: old\n").expect("settings");
    fs::write(root.join("README.md"), "mode: old\n").expect("unrelated");
    let server = server_for_workspace_root(&root).await;
    let query = SearchTextParams {
        query: "mode: old".into(),
        include_hidden: Some(true),
        path_regex: Some(r"^\.data/".into()),
        limit: Some(2),
        ..Default::default()
    };
    let result = server
        .search_text(Parameters(query.clone()))
        .await
        .expect("search")
        .0;
    assert_eq!(result.total_matches, 3);
    assert_eq!(result.matches.len(), 2);
    assert!(result.result_handle.is_none());
    // The NUL is in the header, outside both matched lines.
    assert!(result.matches.iter().all(|row| {
        row.excerpt.as_ref() == "[Binary match: excerpt omitted]" && row.match_id.is_none()
    }));
    assert!(result.recovery.correction_hint.is_some());
    let NextActionTarget::SearchText(retry) = &result.recovery.next_actions[0].target else {
        panic!("expected a filtered retry");
    };
    let source = server
        .search_text(Parameters(retry.clone()))
        .await
        .expect("retry")
        .0;
    assert_eq!(source.total_matches, 1);
    assert_eq!(source.matches[0].path, ".data/settings.yml");
    assert_eq!(source.matches[0].excerpt.as_ref(), "mode: old");
    assert!(source.result_handle.is_some() && source.matches[0].match_id.is_some());
    assert!(source.recovery.correction_hint.is_none());
    let filtered = server
        .search_text(Parameters(SearchTextParams {
            exclude_glob: Some("*.yml".into()),
            ..query
        }))
        .await
        .expect("existing exclusion")
        .0;
    assert!(filtered.recovery.next_actions.is_empty());
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn core_search_text_compact_opt_in_keeps_context_efficiency_and_freshness_metadata() {
    let workspace_root = temp_workspace_root("search-text-compact-context-efficiency");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source dir");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn compact_text_context_efficiency_marker() {}\n",
    )
    .expect("failed to seed source");

    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;
    seed_manifest_snapshot(
        &workspace_root,
        &repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "compact_text_context_efficiency_marker".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some(repository_id),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(10),
            response_mode: None,
            include_context_efficiency: Some(true),
            ..Default::default()
        }))
        .await
        .expect("compact search_text with context-efficiency should succeed")
        .0;

    let metadata = response
        .metadata
        .expect("compact search_text should keep opted-in metadata");
    assert!(
        metadata.context_efficiency.is_some(),
        "compact search_text should include requested context-efficiency metadata"
    );
    let metadata_value =
        serde_json::to_value(&metadata).expect("search_text metadata should serialize");
    assert!(
        metadata_value.get("freshness_basis").is_none(),
        "compact search_text should not expose cache/freshness internals"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_read_match_defaults_to_text_first_output() {
    let server = server_for_fixture().await;
    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "hello from fixture".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(10),
            ..Default::default()
        }))
        .await
        .expect("compact search_text should succeed")
        .0;
    let handle = response
        .result_handle
        .clone()
        .expect("compact search_text should return a result handle");
    let match_id = response.matches[0]
        .match_id
        .clone()
        .expect("compact search_text matches should expose match ids");

    let opened = server
        .read_match(Parameters(ReadMatchParams {
            result_handle: handle,
            match_id,
            before: None,
            after: None,
            presentation_mode: None,
            include_context_efficiency: None,
            origin: None,
        }))
        .await
        .expect("default read_match should succeed");

    assert!(
        opened.structured_content.is_none(),
        "text-mode read_match must not include structured_content because some clients hide content[] when structuredContent is present"
    );
    let text = tool_result_text(&opened);
    assert_eq!(
        text,
        "pub fn greeting() -> &'static str {\n    \"hello from fixture\"\n}"
    );
    assert!(
        !text.contains("path:") && !text.contains("line_window:"),
        "text-mode read_match should return only file content"
    );
}

#[tokio::test]
async fn core_search_text_context_lines_and_per_file_limits_shape_results() {
    let workspace_root = temp_workspace_root("search-text-context-and-per-file-limit");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "fn alpha() {\n    target();\n}\n\nfn beta() {\n    target();\n}\n",
    )
    .expect("failed to seed first source file");
    fs::write(
        src_root.join("other.rs"),
        "fn gamma() {\n    target();\n}\n\nfn delta() {\n    target();\n}\n",
    )
    .expect("failed to seed second source file");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "target".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"^src/.*\.rs$".to_owned()),
            limit: Some(10),
            context_lines: Some(1),
            case_sensitive: None,
            ignore_case: None,
            word: None,
            files_with_matches: None,
            count_only: None,
            glob: None,
            exclude_glob: None,
            include_hidden: None,
            max_count_per_file: Some(1),
            collapse_by_file: Some(false),
            ..Default::default()
        }))
        .await
        .expect("search_text shaping should succeed")
        .0;

    assert_eq!(response.total_matches, 4);
    assert_eq!(response.matches.len(), 2);
    assert!(response.metadata.is_none());
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.match_id.is_some()),
        "shaped compact results should still expose match ids"
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.target_ref.is_some()),
        "every handle-bound text row should publish its executable target_ref"
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.excerpt.contains('\n')),
        "context_lines should expand inline excerpts beyond a single line"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_search_text_collapse_by_file_returns_one_hit_per_path() {
    let workspace_root = temp_workspace_root("search-text-collapse-by-file");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "fn alpha() { target(); }\nfn beta() { target(); }\n",
    )
    .expect("failed to seed first source file");
    fs::write(
        src_root.join("other.rs"),
        "fn gamma() { target(); }\nfn delta() { target(); }\n",
    )
    .expect("failed to seed second source file");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "target".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"^src/.*\.rs$".to_owned()),
            limit: Some(10),
            collapse_by_file: Some(true),
            ..Default::default()
        }))
        .await
        .expect("collapse-by-file search_text should succeed")
        .0;

    assert_eq!(response.total_matches, 4);
    assert_eq!(response.matches.len(), 2);
    let unique_paths = response
        .matches
        .iter()
        .map(|matched| matched.path.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(unique_paths.len(), 2);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_search_hybrid_returns_deterministic_matches_and_metadata_only() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let first = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("search_hybrid should succeed")
        .0;
    let second = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("search_hybrid should be deterministic")
        .0;

    let mut first_matches = first.matches.clone();
    let mut second_matches = second.matches.clone();
    for matched in &mut first_matches {
        matched.target_ref = None;
    }
    for matched in &mut second_matches {
        matched.target_ref = None;
    }
    assert_eq!(first_matches, second_matches);
    assert!(
        first
            .matches
            .iter()
            .zip(&second.matches)
            .all(|(first, second)| {
                first.match_id == second.match_id
                    && first
                        .target_ref
                        .as_ref()
                        .and_then(|target| target.target_scope())
                        == second
                            .target_ref
                            .as_ref()
                            .and_then(|target| target.target_scope())
                    && first.target_ref.is_some()
                    && second.target_ref.is_some()
            }),
        "deterministic search rows must issue fresh, same-session target refs"
    );
    assert_eq!(first.matches.len(), 1);
    assert_eq!(first.matches[0].repository_id, repository_id);
    assert_eq!(first.matches[0].path, "src/lib.rs");
    assert_eq!(first.matches[0].line, 2);
    assert_eq!(first.matches[0].column, 6);
    assert_eq!(
        first.matches[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.start_line),
        Some(2)
    );
    assert_eq!(
        first.matches[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.start_column),
        Some(6)
    );
    assert!(
        first.matches[0].blended_score >= 0.0,
        "hybrid blended score should be non-negative"
    );

    let structured: serde_json::Value =
        serde_json::to_value(&first).expect("search_hybrid response should serialize");
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_capability"))
            .and_then(|value| value.get("requested_language"))
            .and_then(|value| value.as_str()),
        Some("rust")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_capability"))
            .and_then(|value| value.get("semantic_chunking"))
            .and_then(|value| value.as_str()),
        Some("optional_accelerator")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_capability"))
            .and_then(|value| value.get("capabilities"))
            .and_then(|value| value.get("symbol_corpus"))
            .and_then(|value| value.as_str()),
        Some("core")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_capability"))
            .and_then(|value| value.get("semantic_accelerator"))
            .and_then(|value| value.get("tier"))
            .and_then(|value| value.as_str()),
        Some("optional_accelerator")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_capability"))
            .and_then(|value| value.get("semantic_accelerator"))
            .and_then(|value| value.get("state"))
            .and_then(|value| value.as_str()),
        Some("disabled_by_request")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("channels"))
            .and_then(|value| value.get("lexical_manifest"))
            .and_then(|value| value.get("status"))
            .and_then(|value| value.as_str()),
        Some("ok")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("channels"))
            .and_then(|value| value.get("path_surface_witness"))
            .and_then(|value| value.get("status"))
            .and_then(|value| value.as_str()),
        Some("filtered")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("channels"))
            .and_then(|value| value.get("semantic"))
            .and_then(|value| value.get("status"))
            .and_then(|value| value.as_str()),
        Some("disabled")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_status"))
            .and_then(|value| value.as_str()),
        Some("disabled")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_enabled"))
            .and_then(|value| value.as_bool()),
        Some(false)
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_requested"))
            .and_then(|value| value.as_bool()),
        Some(false)
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_candidate_count"))
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_hit_count"))
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_match_count"))
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_reason"))
            .and_then(|value| value.as_str()),
        Some("semantic channel disabled by request toggle")
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("warning"))
            .and_then(|value| value.as_str()),
        Some(
            "semantic retrieval is disabled; results are ranked from lexical and graph signals only (semantic channel disabled by request toggle)"
        )
    );
    for field in [
        "semantic_requested",
        "semantic_enabled",
        "semantic_status",
        "semantic_reason",
        "semantic_hit_count",
        "semantic_match_count",
        "warning",
    ] {
        assert!(
            structured.get(field).is_none(),
            "search_hybrid should omit duplicate top-level field `{field}` when metadata is present"
        );
    }
    assert!(
        structured
            .get("metadata")
            .and_then(|value| value.get("stage_attribution"))
            .and_then(|value| value.get("candidate_intake"))
            .and_then(|value| value.get("output_count"))
            .and_then(|value| value.as_u64())
            .is_some_and(|value| value >= 1),
        "search_hybrid metadata should expose candidate intake counts"
    );
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("stage_attribution"))
            .and_then(|value| value.get("semantic_retrieval"))
            .and_then(|value| value.get("output_count"))
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert!(
        structured
            .get("metadata")
            .and_then(|value| value.get("stage_attribution"))
            .and_then(|value| value.get("scan"))
            .and_then(|value| value.get("elapsed_us"))
            .and_then(|value| value.as_u64())
            .is_some(),
        "search_hybrid metadata should expose additive stage attribution"
    );
    let second_metadata = second
        .metadata
        .as_ref()
        .map(|metadata| serde_json::to_value(metadata).expect("metadata should serialize"));
    assert_eq!(
        structured
            .get("metadata")
            .and_then(|value| value.get("semantic_status"))
            .and_then(|value| value.as_str()),
        second_metadata
            .as_ref()
            .and_then(|value| value.get("semantic_status"))
            .and_then(|value| value.as_str()),
        "metadata-only semantic ranking metadata should remain deterministic"
    );
    let cache_debug_cacheable = structured
        .get("metadata")
        .and_then(|value| value.get("cache_debug"))
        .and_then(|value| value.get("cacheable"))
        .and_then(|value| value.as_bool());
    if cache_debug_cacheable == Some(true) {
        let first_stage_keys = structured
            .get("metadata")
            .and_then(|value| value.get("stage_attribution"))
            .and_then(|value| value.as_object())
            .map(|map| map.keys().cloned().collect::<Vec<_>>());
        let second_stage_keys = second_metadata
            .as_ref()
            .and_then(|value| value.get("stage_attribution"))
            .and_then(|value| value.as_object())
            .map(|map| map.keys().cloned().collect::<Vec<_>>());
        assert_eq!(
            first_stage_keys, second_stage_keys,
            "cacheable search_hybrid responses should keep stage attribution stages stable within the session"
        );
    } else {
        assert!(
            second_metadata
                .as_ref()
                .and_then(|value| value.get("stage_attribution"))
                .and_then(|value| value.get("scan"))
                .and_then(|value| value.get("elapsed_us"))
                .and_then(|value| value.as_u64())
                .is_some(),
            "non-cacheable search_hybrid responses should still report stage attribution on repeated calls"
        );
    }
}

#[tokio::test]
async fn core_search_hybrid_defaults_to_compact_with_handles() {
    let server = server_for_fixture().await;
    let response = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect("compact search_hybrid should succeed")
        .0;

    // Compact responses signal lexical-only ranking in `ranking_note`, not readiness metadata.
    assert!(
        response.metadata.is_none(),
        "compact search_hybrid without context_efficiency should omit metadata when semantic is off"
    );
    assert_eq!(
        response.ranking_note.as_deref(),
        Some("discovery_only; lexical_only (semantic not contributing); confirm with exact search")
    );
    assert!(
        !response.recovery.suggested_next.is_empty(),
        "compact hybrid should still suggest exact pivots"
    );
    for next in &response.recovery.suggested_next {
        if next.tool == "search_symbol" || next.tool == "search_text" {
            let pivot = next.query.as_deref().unwrap_or("");
            assert!(
                !pivot.is_empty() && !pivot.contains(char::is_whitespace),
                "exact pivot query should be a single token, got {pivot:?}"
            );
            if next.tool == "search_symbol" {
                assert!(
                    pivot.contains('_')
                        || (pivot.chars().any(|c| c.is_ascii_lowercase())
                            && pivot.chars().any(|c| c.is_ascii_uppercase())),
                    "search_symbol pivot should be snake_case or camelCase, got {pivot:?}"
                );
            }
        }
    }
    assert!(
        response.result_handle.is_some(),
        "compact search_hybrid should return a result handle"
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.match_id.is_some()),
        "compact search_hybrid matches should expose match ids"
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.target_ref.is_some()),
        "every handle-bound hybrid row should publish its executable target_ref"
    );

    let explicit_false = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: None,
            include_context_efficiency: Some(false),
        }))
        .await
        .expect("compact search_hybrid with explicit false context efficiency should succeed")
        .0;
    assert!(
        explicit_false.metadata.is_none(),
        "compact search_hybrid should omit readiness metadata even with explicit false context_efficiency"
    );
    assert_eq!(
        explicit_false.ranking_note.as_deref(),
        Some("discovery_only; lexical_only (semantic not contributing); confirm with exact search")
    );
}

#[tokio::test]
async fn core_search_hybrid_compact_hides_semantic_readiness_while_full_keeps_it() {
    let server = server_for_fixture().await;
    let full = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("full search_hybrid should succeed")
        .0;
    let full_metadata = full
        .metadata
        .as_ref()
        .expect("full search_hybrid should expose metadata when semantic is off");
    assert_eq!(full_metadata.lexical_only_mode, Some(true));
    assert!(
        full_metadata
            .warning
            .as_deref()
            .is_some_and(|warning| warning.contains("semantic retrieval is disabled")),
        "full mode should keep semantic readiness warning for operators"
    );

    let compact = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect("compact search_hybrid should succeed")
        .0;
    assert!(
        compact.metadata.is_none(),
        "compact search_hybrid must omit readiness metadata dump (status/warnings/hit counts)"
    );
    assert_eq!(
        compact.ranking_note.as_deref(),
        Some("discovery_only; lexical_only (semantic not contributing); confirm with exact search"),
        "compact must still signal lexical-only via ranking_note when semantic is off"
    );
    assert!(
        !compact.matches.is_empty() || full.matches.is_empty(),
        "compact should still return the same hit presence as the corpus allows"
    );
    if !full.matches.is_empty() {
        assert!(
            !compact.matches.is_empty(),
            "compact should still return matches when full does"
        );
    }
}

#[tokio::test]
async fn core_search_text_emits_display_savings_without_response_opt_in() {
    let workspace_root = temp_workspace_root("search-text-display-context-efficiency");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source dir");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn display_context_efficiency_marker() {}\n",
    )
    .expect("failed to seed source");

    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;
    seed_manifest_snapshot(
        &workspace_root,
        &repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    let events = Arc::new(Mutex::new(Vec::<ToolCallDisplayEvent>::new()));
    let captured_events = Arc::clone(&events);
    server.set_tool_call_display_sink(Some(Arc::new(move |event| {
        captured_events
            .lock()
            .expect("display event mutex should not be poisoned")
            .push(event);
    })));

    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "display_context_efficiency_marker".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some(repository_id),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(10),
            response_mode: None,
            include_context_efficiency: None,
            ..Default::default()
        }))
        .await
        .expect("compact search_text should succeed")
        .0;

    assert!(
        response
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.context_efficiency.as_ref())
            .is_none(),
        "display-only context savings must not attach response metadata"
    );
    let events = events
        .lock()
        .expect("display event mutex should not be poisoned");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event.tool_name, "search_text");
    assert_eq!(event.status, ToolCallDisplayStatus::Ok);
    assert!(event.context_saved_percent.is_some());
}

#[tokio::test]
async fn core_search_text_display_savings_uses_matched_file_percent() {
    let workspace_root = temp_workspace_root("search-text-display-matched-file-efficiency");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source dir");
    let marker_line = "pub fn matched_file_display_context_marker() {}\n";
    fs::write(
        workspace_root.join("src/lib.rs"),
        format!("{marker_line}{}\n", "x".repeat(2_000)),
    )
    .expect("failed to seed matched source");
    fs::write(workspace_root.join("src/other.rs"), "y".repeat(4_000))
        .expect("failed to seed corpus source");

    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;
    seed_manifest_snapshot(
        &workspace_root,
        &repository_id,
        "snapshot-001",
        &["src/lib.rs", "src/other.rs"],
    );
    let events = Arc::new(Mutex::new(Vec::<ToolCallDisplayEvent>::new()));
    let captured_events = Arc::clone(&events);
    server.set_tool_call_display_sink(Some(Arc::new(move |event| {
        captured_events
            .lock()
            .expect("display event mutex should not be poisoned")
            .push(event);
    })));

    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "matched_file_display_context_marker".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some(repository_id),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(10),
            response_mode: None,
            include_context_efficiency: Some(true),
            ..Default::default()
        }))
        .await
        .expect("search_text with context efficiency should succeed")
        .0;

    let metadata = response
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.context_efficiency.as_ref())
        .expect("response should include context-efficiency metadata");
    assert_ne!(
        metadata.matched_file_context_saved_percent_estimate,
        metadata.corpus_context_saved_percent_estimate,
        "test fixture must distinguish matched-file savings from corpus savings"
    );
    let events = events
        .lock()
        .expect("display event mutex should not be poisoned");
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].context_saved_percent,
        metadata.matched_file_context_saved_percent_estimate
    );
}

#[tokio::test]
async fn core_read_match_invalid_handle_emits_failed_display_event() {
    let server = server_for_fixture().await;
    let events = Arc::new(Mutex::new(Vec::<ToolCallDisplayEvent>::new()));
    let captured_events = Arc::clone(&events);
    server.set_tool_call_display_sink(Some(Arc::new(move |event| {
        captured_events
            .lock()
            .expect("display event mutex should not be poisoned")
            .push(event);
    })));

    let error = server
        .read_match(Parameters(ReadMatchParams {
            result_handle: "missing-handle".to_owned(),
            match_id: "missing-match".to_owned(),
            before: None,
            after: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
            origin: None,
        }))
        .await
        .expect_err("invalid read_match handle should fail");

    assert_eq!(error.code, ErrorCode::RESOURCE_NOT_FOUND);
    let events = events
        .lock()
        .expect("display event mutex should not be poisoned");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event.tool_name, "read_match");
    assert_eq!(event.status, ToolCallDisplayStatus::Failed);
    assert!(event.context_saved_percent.is_none());
}

#[tokio::test]
async fn core_search_hybrid_compact_opt_in_keeps_context_efficiency_metadata() {
    let workspace_root = temp_workspace_root("search-hybrid-compact-context-efficiency");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source dir");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn compact_context_efficiency_marker() {}\n",
    )
    .expect("failed to seed source");

    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;
    seed_manifest_snapshot(
        &workspace_root,
        &repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    let response = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "compact_context_efficiency_marker".to_owned(),
            repository_id: Some(repository_id),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: None,
            include_context_efficiency: Some(true),
        }))
        .await
        .expect("compact opt-in search_hybrid should succeed")
        .0;

    let metadata = response
        .metadata
        .as_ref()
        .expect("compact opt-in should retain metadata");
    let context_efficiency = metadata
        .context_efficiency
        .as_ref()
        .expect("compact opt-in should retain context-efficiency metadata");
    assert_eq!(context_efficiency.indexed_readable_files, 1);
    assert!(context_efficiency.indexed_readable_bytes > 0);
    assert_eq!(context_efficiency.returned_match_count, Some(1));
    assert_eq!(context_efficiency.returned_unique_paths, Some(1));
    assert!(
        context_efficiency
            .returned_source_bytes_estimate
            .unwrap_or(0)
            > 0
    );
    assert_eq!(metadata.channels.len(), 0);
    assert!(metadata.stage_attribution.is_none());
    assert!(
        metadata.lexical_only_mode.is_none(),
        "compact opt-in must not surface lexical_only_mode readiness"
    );
    assert!(
        metadata.warning.is_none(),
        "compact opt-in must not surface semantic readiness warnings"
    );
    let response_value = serde_json::to_value(&response).expect("response should serialize");
    assert!(response_value.get("note").is_none());

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_search_hybrid_code_shaped_queries_surface_exact_assistance_and_rank_reasons() {
    let workspace_root = temp_workspace_root("search-hybrid-code-shaped-assistance");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source dir");
    fs::create_dir_all(workspace_root.join("tests")).expect("failed to create tests dir");
    fs::create_dir_all(workspace_root.join(".git")).expect("failed to create git dir");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn capture_screen() -> &'static str {\n    \"capture_screen\"\n}\n",
    )
    .expect("failed to seed runtime source");
    fs::write(
        workspace_root.join("tests/capture_screen_flow.rs"),
        "#[test]\nfn smoke_test() {\n    assert!(true);\n}\n",
    )
    .expect("failed to seed witness-style test file");
    fs::write(workspace_root.join(".gitignore"), "*.tmp\n").expect("failed to seed ignore file");

    let server = server_for_workspace_root(&workspace_root).await;
    let full = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "capture_screen".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("full search_hybrid should succeed for code-shaped query")
        .0;

    let metadata = full
        .metadata
        .as_ref()
        .expect("full response should expose metadata");
    assert_eq!(
        metadata.query_shape,
        Some(SearchHybridQueryShape::CodeShaped)
    );
    assert_eq!(metadata.lexical_only_mode, Some(true));
    let exact_assistance = metadata
        .exact_pivot_assistance
        .as_ref()
        .expect("code-shaped lexical-only query should report exact assistance");
    assert!(exact_assistance.applied);
    assert!(exact_assistance.exact_symbol_hit_count >= 1);
    assert!(exact_assistance.exact_text_hit_count >= 1);
    assert!(exact_assistance.boosted_match_count >= 1);
    assert_eq!(full.matches[0].path, "src/lib.rs");
    assert!(
        full.matches[0]
            .rank_reasons
            .contains(&SearchHybridRankReason::ExactTextMatch)
    );
    assert!(
        full.matches[0]
            .rank_reasons
            .contains(&SearchHybridRankReason::StrongLexicalAnchor)
    );

    let compact = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "capture_screen".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect("compact search_hybrid should succeed for code-shaped query")
        .0;

    assert!(
        compact.metadata.is_none(),
        "compact search_hybrid must not surface lexical_only_mode field or readiness warnings in metadata"
    );
    assert_eq!(
        compact.ranking_note.as_deref(),
        Some("discovery_only; lexical_only (semantic not contributing); confirm with exact search")
    );
    assert_eq!(compact.matches[0].path, "src/lib.rs");
    assert_eq!(
        compact.matches[0].rank_reasons,
        full.matches[0].rank_reasons
    );
    assert!(
        compact.matches[0].match_id.is_some(),
        "compact search_hybrid should still expose match ids"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_search_hybrid_puts_exact_hits_first_only_for_code_shaped_queries() {
    let workspace_root = temp_workspace_root("search-hybrid-exact-hits-first");
    for (path, content) in [
        (
            "src/platform/host.rs",
            "//! The platform host bridge.\n\n/// Starts the platform host bridge.\npub fn start_host() {}\n",
        ),
        (
            "src/platform/bridge.rs",
            "//! The bridge between platform and host.\npub fn open_bridge() {}\n",
        ),
        (
            "NOTICE.md",
            "The platform host bridge contains code under the Apache_License_Terms.\n",
        ),
        ("src/ui/screen.rs", "pub fn capture_screen() {}\n"),
        (
            "docs/capture_screen.md",
            "# Capture screen\n\nTo capture the screen, call capture_screen, then capture_screen again.\n",
        ),
        (".gitignore", "*.tmp\n"),
    ] {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("fixture file should have a parent"))
            .expect("failed to create fixture dir");
        fs::write(path, content).expect("failed to seed fixture file");
    }
    fs::create_dir_all(workspace_root.join(".git")).expect("failed to create git dir");

    let server = server_for_workspace_root(&workspace_root).await;
    let ask = async |query: &str| {
        server
            .search_hybrid(Parameters(SearchHybridParams {
                query: query.to_owned(),
                repository_id: Some("repo-001".to_owned()),
                language: None,
                limit: Some(10),
                weights: None,
                semantic: Some(false),
                response_mode: Some(ResponseMode::Full),
                include_context_efficiency: None,
            }))
            .await
            .expect("search_hybrid should succeed")
            .0
            .matches
    };

    // An exact symbol query promotes the definition over a higher-scoring document.
    let code = ask("capture_screen").await;
    assert_eq!(code[0].path, "src/ui/screen.rs");
    assert_eq!(code[1].path, "docs/capture_screen.md");
    assert!(code[1].blended_score > code[0].blended_score);

    // A symbol-like license name in NOTICE must not reorder results for a prose query.
    let sentence = ask("Which files define the platform host bridge?").await;
    assert_eq!(sentence[0].path, "src/platform/host.rs");
    assert!(sentence.iter().any(|matched| matched.path == "NOTICE.md"));
    assert!(sentence.is_sorted_by(|left, right| left.blended_score >= right.blended_score));

    cleanup_workspace_root(&workspace_root);
}

/// Files without the requested identifier fill remaining rows after identifier matches.
#[tokio::test]
async fn core_search_hybrid_says_when_it_leaves_out_files_without_the_name() {
    let workspace_root = temp_workspace_root("search-hybrid-left-out-files");
    fs::create_dir_all(workspace_root.join(".git")).expect("failed to create git dir");
    fs::write(workspace_root.join("limits.conf"), "MAX_TABLE_SIZE = 9\n")
        .expect("failed to seed fixture file");
    let sentence = "How the parser reads a file.\n";
    for number in 0..5 {
        let path = workspace_root.join(format!("note{number}.md"));
        fs::write(path, sentence).expect("failed to seed fixture file");
    }

    let server = server_for_workspace_root(&workspace_root).await;
    let few_matches = [(3, 3, true), (6, 6, false), (20, 6, false)];
    // Repeated hits in one note can exhaust the text budget before reaching the other files.
    let many_matches = [(3, 2, true), (20, 2, true), (200, 6, false)];
    let cases = few_matches.map(|case| (1, case));
    let cases = cases
        .into_iter()
        .chain(many_matches.map(|case| (150, case)));
    for (lines_of_first_note, (limit, returned, is_cut)) in cases {
        let note = sentence.repeat(lines_of_first_note);
        fs::write(workspace_root.join("note0.md"), note).expect("failed to seed fixture file");
        let response = server
            .search_hybrid(Parameters(SearchHybridParams {
                query: "Which parser reads MAX_TABLE_SIZE?".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                language: None,
                limit: Some(limit),
                weights: None,
                semantic: Some(false),
                response_mode: Some(ResponseMode::Full),
                include_context_efficiency: None,
            }))
            .await
            .expect("search_hybrid should succeed")
            .0;
        let paths = response.matches.iter().map(|matched| &matched.path);
        let paths = paths.collect::<Vec<_>>();
        assert_eq!(paths[0], "limits.conf", "{paths:?}");
        assert_eq!(paths.len(), returned, "{paths:?}");
        let completeness = serde_json::to_value(&response.completeness).expect("completeness");
        assert_eq!(
            completeness["truncated"], is_cut,
            "limit {limit}: {completeness}"
        );
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_search_hybrid_rejects_empty_query_with_typed_invalid_params() {
    let server = server_for_fixture().await;
    let error = match server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "   ".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: None,
            limit: Some(10),
            weights: None,
            semantic: None,
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
    {
        Ok(_) => panic!("empty search_hybrid query should be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error.message, "query must not be empty",
        "empty search_hybrid queries should return the typed invalid_params message"
    );
}

#[tokio::test]
async fn core_search_hybrid_surfaces_degraded_warning_when_semantic_runtime_fails_non_strict() {
    let workspace_root = fresh_fixture_root("tool-handlers-core-hybrid-degraded");
    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root])
        .expect("fixture root must produce valid config");
    config.semantic_runtime = SemanticRuntimeConfig {
        enabled: true,
        provider: Some(SemanticRuntimeProvider::OpenAi),
        model: Some("text-embedding-3-small".to_owned()),
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let server = server_for_config_with_semantic_runtime_credentials(
        config,
        SemanticRuntimeCredentials::default(),
    );
    attach_session_repositories(&server).await;

    let response = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(true),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("non-strict semantic startup failure should degrade, not hard-fail")
        .0;

    let metadata = serde_json::to_value(
        response
            .metadata
            .as_ref()
            .expect("search_hybrid should emit structured metadata"),
    )
    .expect("metadata should serialize");
    assert_eq!(
        metadata
            .get("channels")
            .and_then(|value| value.get("semantic"))
            .and_then(|value| value.get("status"))
            .and_then(|value| value.as_str()),
        Some("degraded")
    );
    assert_eq!(
        metadata
            .get("semantic_status")
            .and_then(|value| value.as_str()),
        Some("degraded")
    );
    assert_eq!(
        metadata
            .get("semantic_enabled")
            .and_then(|value| value.as_bool()),
        Some(false)
    );
    assert_eq!(
        metadata
            .get("semantic_requested")
            .and_then(|value| value.as_bool()),
        Some(true)
    );
    assert_eq!(
        metadata
            .get("semantic_candidate_count")
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert_eq!(
        metadata
            .get("semantic_hit_count")
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert_eq!(
        metadata
            .get("semantic_match_count")
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert!(
        metadata
            .get("semantic_reason")
            .and_then(|value| value.as_str())
            .is_some_and(|reason| reason.contains("semantic runtime validation failed")),
        "degraded semantic reason should explain the validation failure"
    );
    assert!(
        metadata
            .get("warning")
            .and_then(|value| value.as_str())
            .is_some_and(|warning| warning.starts_with(
                "semantic retrieval is degraded; semantic contribution may be partial"
            )),
        "degraded search_hybrid response should emit a clear warning"
    );
    assert_eq!(
        metadata
            .get("semantic_capability")
            .and_then(|value| value.get("semantic_chunking"))
            .and_then(|value| value.as_str()),
        Some("optional_accelerator")
    );
    assert_eq!(
        metadata
            .get("semantic_capability")
            .and_then(|value| value.get("semantic_accelerator"))
            .and_then(|value| value.get("state"))
            .and_then(|value| value.as_str()),
        Some("degraded_runtime")
    );
    assert_eq!(
        metadata
            .get("semantic_capability")
            .and_then(|value| value.get("semantic_accelerator"))
            .and_then(|value| value.get("status"))
            .and_then(|value| value.as_str()),
        Some("degraded")
    );
}

#[tokio::test]
async fn core_search_hybrid_marks_unsupported_semantic_language_filters_as_unavailable() {
    let workspace_root = fresh_fixture_root("tool-handlers-core-hybrid-unavailable");
    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root])
        .expect("fixture root must produce valid config");
    config.semantic_runtime = SemanticRuntimeConfig {
        enabled: true,
        provider: Some(SemanticRuntimeProvider::OpenAi),
        model: Some("text-embedding-3-small".to_owned()),
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let server = server_for_config(config);
    attach_session_repositories(&server).await;

    let response = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("typescript".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(true),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("unsupported semantic language filters should degrade to metadata, not fail")
        .0;

    let metadata = serde_json::to_value(
        response
            .metadata
            .as_ref()
            .expect("search_hybrid should emit structured metadata"),
    )
    .expect("metadata should serialize");
    assert_eq!(
        metadata
            .get("semantic_capability")
            .and_then(|value| value.get("semantic_chunking"))
            .and_then(|value| value.as_str()),
        Some("unsupported")
    );
    assert_eq!(
        metadata
            .get("semantic_capability")
            .and_then(|value| value.get("capabilities"))
            .and_then(|value| value.get("symbol_corpus"))
            .and_then(|value| value.as_str()),
        Some("core")
    );
    assert_eq!(
        metadata
            .get("semantic_capability")
            .and_then(|value| value.get("semantic_accelerator"))
            .and_then(|value| value.get("tier"))
            .and_then(|value| value.as_str()),
        Some("unsupported")
    );
    assert_eq!(
        metadata
            .get("semantic_capability")
            .and_then(|value| value.get("semantic_accelerator"))
            .and_then(|value| value.get("state"))
            .and_then(|value| value.as_str()),
        Some("unsupported_language")
    );
    assert_eq!(
        metadata
            .get("semantic_status")
            .and_then(|value| value.as_str()),
        Some("unavailable")
    );
    assert_eq!(
        metadata
            .get("semantic_reason")
            .and_then(|value| value.as_str()),
        Some("requested language filter 'typescript' does not support semantic_chunking")
    );
    assert!(
        metadata
            .get("warning")
            .and_then(|value| value.as_str())
            .is_some_and(|warning| warning.contains("semantic retrieval is unavailable")),
        "unsupported semantic language filters should surface an unavailable warning"
    );
}

#[tokio::test]
async fn core_search_hybrid_strict_semantic_requires_startup_credentials() {
    let workspace_root = fresh_fixture_root("tool-handlers-core-hybrid-strict");
    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root])
        .expect("fixture root must produce valid config");
    config.semantic_runtime = SemanticRuntimeConfig {
        enabled: true,
        provider: Some(SemanticRuntimeProvider::OpenAi),
        model: Some("text-embedding-3-small".to_owned()),
        strict_mode: true,
        openai_compat_endpoint: None,
    };
    // Force empty process credentials so ambient OPENAI_API_KEY cannot satisfy startup.
    let server = server_for_config_with_semantic_runtime_credentials(
        config,
        SemanticRuntimeCredentials::default(),
    );
    attach_session_repositories(&server).await;

    let error = match server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "hello from fixture".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: None,
            limit: Some(10),
            weights: None,
            semantic: Some(true),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
    {
        Ok(_) => panic!("strict semantic startup failure should return typed error"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INTERNAL_ERROR);
    assert_eq!(error_code_tag(&error), Some("unavailable"));
    assert_eq!(retryable_tag(&error), Some(true));
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("semantic_status"))
            .and_then(|value| value.as_str()),
        Some("strict_failure")
    );
}

#[tokio::test]
async fn core_search_text_rejects_abusive_path_regex_with_typed_invalid_params() {
    let server = server_for_fixture().await;
    let abusive_path_regex = "a".repeat(600);
    let error = match server
        .search_text(Parameters(SearchTextParams {
            query: "hello".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(abusive_path_regex.clone()),
            limit: Some(10),
            ..Default::default()
        }))
        .await
    {
        Ok(_) => panic!("abusive path_regex should be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert!(
        error.message.contains("invalid path_regex"),
        "unexpected error message: {}",
        error.message
    );
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("path_regex"))
            .and_then(|value| value.as_str()),
        Some(abusive_path_regex.as_str())
    );
}

#[tokio::test]
async fn core_read_file_enforces_effective_max_bytes_clamp() {
    let workspace_root = temp_workspace_root("read-file-max-clamp");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(src_root.join("lib.rs"), "0123456789")
        .expect("failed to seed temporary fixture source");

    let server = server_for_workspace_root_with_max_file_bytes(&workspace_root, 4).await;
    let error = match server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            max_bytes: Some(1024),
            start_line: None,
            end_line: None,
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
    {
        Ok(_) => panic!("effective max clamp should reject oversized file"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("max_bytes"))
            .and_then(|value| value.as_u64()),
        Some(4)
    );
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("suggested_max_bytes"))
            .and_then(|value| value.as_u64()),
        Some(4)
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn extended_explore_probe_zoom_and_refine_are_deterministic() {
    let workspace_root = temp_workspace_root("explore-deterministic");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create explorer fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub fn demo() {\n\
         \x20\x20\x20\x20let needle_alpha = 1;\n\
         \x20\x20\x20\x20let helper_alpha = needle_alpha;\n\
         \x20\x20\x20\x20let needle_beta = 2;\n\
         \x20\x20\x20\x20let helper_beta = needle_beta;\n\
         \x20\x20\x20\x20let needle_gamma = 3;\n\
         }\n",
    )
    .expect("failed to seed explorer fixture");

    let server = extended_runtime_server_for_workspace_root(&workspace_root).await;
    let probe_params = ExploreParams {
        path: "src/lib.rs".to_owned(),
        repository_id: Some("repo-001".to_owned()),
        operation: ExploreOperation::Probe,
        query: Some("let needle_".to_owned()),
        pattern_type: Some(SearchPatternType::Literal),
        anchor: None,
        context_lines: Some(1),
        max_matches: Some(2),
        resume_from: None,
        continuation: None,
        presentation_mode: None,
        include_context_efficiency: None,
    };

    let first: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(probe_params.clone()))
            .await
            .expect("explore probe should succeed"),
    );
    let second: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(probe_params))
            .await
            .expect("explore probe should be deterministic"),
    );
    // Each call allocates its own opaque continuation token.
    let mut comparable_first = first.clone();
    comparable_first.completeness.continuation = None;
    let mut comparable_second = second;
    comparable_second.completeness.continuation = None;
    assert_eq!(comparable_first, comparable_second);
    assert_eq!(first.total_lines, 7);
    assert_eq!(first.total_matches, 3);
    assert_eq!(first.matches.len(), 2);
    assert!(first.truncated);
    assert_eq!(first.completeness.total, Some(3));
    assert!(!first.completeness.complete);
    assert!(first.completeness.truncated);
    assert_eq!(
        first.resume_from.as_ref().map(|cursor| cursor.line),
        Some(6)
    );
    assert_eq!(
        first.resume_from.as_ref().map(|cursor| cursor.column),
        Some(5)
    );
    assert_eq!(first.matches[0].window.start_line, 1);
    assert_eq!(first.matches[0].window.end_line, 3);
    assert_eq!(first.matches[1].window.start_line, 3);
    assert_eq!(first.matches[1].window.end_line, 5);

    let resumed: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(ExploreParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                operation: ExploreOperation::Probe,
                query: Some("let needle_".to_owned()),
                pattern_type: Some(SearchPatternType::Literal),
                anchor: None,
                context_lines: Some(1),
                max_matches: Some(2),
                resume_from: first.resume_from.clone(),
                continuation: None,
                presentation_mode: None,
                include_context_efficiency: None,
            }))
            .await
            .expect("explore probe resume should succeed"),
    );
    assert_eq!(resumed.total_matches, 3);
    assert_eq!(resumed.matches.len(), 1);
    assert!(!resumed.truncated);
    assert_eq!(resumed.matches[0].start_line, 6);

    let v2_resumed: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(ExploreParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                operation: ExploreOperation::Probe,
                query: Some("let needle_".to_owned()),
                pattern_type: Some(SearchPatternType::Literal),
                anchor: None,
                context_lines: Some(1),
                max_matches: Some(2),
                resume_from: None,
                continuation: first.completeness.continuation.clone(),
                presentation_mode: None,
                include_context_efficiency: None,
            }))
            .await
            .expect("explore v2 continuation should succeed"),
    );
    assert_eq!(v2_resumed.total_matches, 3);
    assert_eq!(v2_resumed.matches.len(), 1);
    assert!(v2_resumed.completeness.complete);

    let anchor = first.matches[1].anchor.clone();
    let zoom: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(ExploreParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                operation: ExploreOperation::Zoom,
                query: None,
                pattern_type: None,
                anchor: Some(anchor.clone()),
                context_lines: Some(1),
                max_matches: None,
                resume_from: None,
                continuation: None,
                presentation_mode: Some(ReadPresentationMode::Json),
                include_context_efficiency: None,
            }))
            .await
            .expect("explore zoom should succeed"),
    );
    assert_eq!(zoom.total_matches, 0);
    assert!(zoom.matches.is_empty());
    assert!(!zoom.truncated);
    assert_eq!(
        zoom.window.as_ref().map(|window| window.start_line),
        Some(3)
    );
    assert_eq!(zoom.window.as_ref().map(|window| window.end_line), Some(5));

    let refine: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(ExploreParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                operation: ExploreOperation::Refine,
                query: Some("helper_".to_owned()),
                pattern_type: Some(SearchPatternType::Literal),
                anchor: Some(anchor),
                context_lines: Some(1),
                max_matches: Some(5),
                resume_from: None,
                continuation: None,
                presentation_mode: None,
                include_context_efficiency: None,
            }))
            .await
            .expect("explore refine should succeed"),
    );
    assert_eq!(refine.scan_scope.start_line, 3);
    assert_eq!(refine.scan_scope.end_line, 5);
    assert_eq!(refine.total_matches, 2);
    assert_eq!(refine.matches.len(), 2);
    assert_eq!(refine.matches[0].start_line, 3);
    assert_eq!(refine.matches[1].start_line, 5);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn extended_explore_zoom_keeps_structured_content_for_text_and_citations() {
    let workspace_root = temp_workspace_root("explore-zoom-text-default");
    fs::create_dir_all(&workspace_root).expect("failed to create explorer fixture");
    let source = "before\na\nb\nc\nd\ne\noutput = await get_output_data()\nf\ng\nh\ni\nj\nafter\n";
    fs::write(workspace_root.join("execution.py"), source)
        .expect("failed to seed explorer fixture");

    let server = extended_runtime_server_for_workspace_root(&workspace_root).await;
    let mut params = ExploreParams {
        path: "execution.py".to_owned(),
        repository_id: Some("repo-001".to_owned()),
        operation: ExploreOperation::Probe,
        query: Some("get_output_data".to_owned()),
        pattern_type: None,
        anchor: None,
        context_lines: Some(5),
        max_matches: None,
        resume_from: None,
        continuation: None,
        presentation_mode: None,
        include_context_efficiency: None,
    };
    let probe: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(params.clone()))
            .await
            .expect("explore probe should succeed"),
    );
    let hit = &probe.matches[0];
    params.operation = ExploreOperation::Zoom;
    params.query = None;
    params.anchor = Some(hit.anchor.clone());

    let schema = rmcp::handler::server::tool::schema_for_type::<ExploreResponse>();
    let validator = jsonschema::validator_for(&serde_json::Value::Object(schema.as_ref().clone()))
        .expect("explore outputSchema should compile");
    let plain = "a\nb\nc\nd\ne\noutput = await get_output_data()\nf\ng\nh\ni\nj";
    let cited =
        "2|a\n3|b\n4|c\n5|d\n6|e\n7|output = await get_output_data()\n8|f\n9|g\n10|h\n11|i\n12|j";
    for (mode, expected) in [
        (None, plain),
        (Some(ReadPresentationMode::Text), plain),
        (Some(ReadPresentationMode::Citation), cited),
    ] {
        params.presentation_mode = mode;
        let response = server
            .explore(Parameters(params.clone()))
            .await
            .expect("explore zoom should succeed");
        assert_eq!(response.content.len(), 1);
        assert_eq!(tool_result_text(&response), expected);
        let structured = response
            .structured_content
            .expect("explore publishes an outputSchema");
        validator
            .validate(&structured)
            .expect("valid explore result");
        let zoom: ExploreResponse = serde_json::from_value(structured).expect("zoom response");
        assert_eq!(zoom.window.as_ref(), Some(&hit.window));
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn extended_explore_rejects_invalid_mode_payloads() {
    let workspace_root = temp_workspace_root("explore-invalid-payloads");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create explorer invalid fixture");
    fs::write(src_root.join("lib.rs"), "pub fn demo() {}\n")
        .expect("failed to seed explorer invalid fixture");

    let server = extended_runtime_server_for_workspace_root(&workspace_root).await;
    let probe_error = server
        .explore(Parameters(ExploreParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            operation: ExploreOperation::Probe,
            query: None,
            pattern_type: None,
            anchor: None,
            context_lines: None,
            max_matches: None,
            resume_from: None,
            continuation: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect_err("probe without query should fail");
    assert_eq!(probe_error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&probe_error), Some("invalid_params"));
    assert_eq!(probe_error.message, "query must not be empty");

    let zoom_error = server
        .explore(Parameters(ExploreParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            operation: ExploreOperation::Zoom,
            query: Some("demo".to_owned()),
            pattern_type: None,
            anchor: None,
            context_lines: None,
            max_matches: None,
            resume_from: None,
            continuation: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect_err("zoom with query should fail");
    assert_eq!(zoom_error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&zoom_error), Some("invalid_params"));
    assert_eq!(zoom_error.message, "query is not allowed for zoom");

    let refine_error = server
        .explore(Parameters(ExploreParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            operation: ExploreOperation::Refine,
            query: Some("demo".to_owned()),
            pattern_type: Some(SearchPatternType::Literal),
            anchor: Some(ExploreAnchor {
                start_line: 1,
                start_column: 8,
                end_line: 1,
                end_column: 12,
            }),
            context_lines: Some(0),
            max_matches: Some(1),
            resume_from: Some(ExploreCursor { line: 2, column: 1 }),
            continuation: None,
            presentation_mode: None,
            include_context_efficiency: None,
        }))
        .await
        .expect_err("refine with resume_from outside scan scope should fail");
    assert_eq!(refine_error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&refine_error), Some("invalid_params"));
    assert_eq!(
        refine_error.message,
        "resume_from must stay within the refine scan scope"
    );

    let text_probe_error = server
        .explore(Parameters(ExploreParams {
            path: "src/lib.rs".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            operation: ExploreOperation::Probe,
            query: Some("demo".to_owned()),
            pattern_type: Some(SearchPatternType::Literal),
            anchor: None,
            context_lines: None,
            max_matches: Some(1),
            resume_from: None,
            continuation: None,
            presentation_mode: Some(ReadPresentationMode::Text),
            include_context_efficiency: None,
        }))
        .await
        .expect_err("probe text mode should fail");
    assert_eq!(text_probe_error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&text_probe_error), Some("invalid_params"));
    assert_eq!(
        text_probe_error.message,
        "presentation_mode=text and presentation_mode=citation are only supported for zoom"
    );

    cleanup_workspace_root(&workspace_root);
}
