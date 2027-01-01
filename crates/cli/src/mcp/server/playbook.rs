//! Extended MCP handlers for playbook execution, trace replay, and citation composition.

use super::*;

impl FriggMcpServer {
    /// Returns an ordered trace of normalized responses and step failures.
    /// A step reporting `invalid_params` aborts the run instead.
    pub(super) async fn playbook_run_impl(
        &self,
        playbook: DeepSearchPlaybook,
    ) -> Result<Json<PlaybookRunResponse>, ErrorData> {
        let started_at = Instant::now();
        let playbook_id = Self::bounded_text(&playbook.playbook_id);
        let step_count = playbook.steps.len();
        let step_tools = playbook
            .steps
            .iter()
            .map(|step| step.tool_name.clone())
            .collect::<Vec<_>>();
        let harness = DeepSearchHarness::new(self.clone());
        let internal_result = harness.run_playbook(&playbook).await;
        let budget_metadata = internal_result
            .as_ref()
            .ok()
            .map(Self::playbook_budget_metadata_from_trace)
            .unwrap_or_else(|| json!({ "resource_budgets": [], "resource_usage": [] }));
        let result: Result<Json<PlaybookRunResponse>, ErrorData> = internal_result
            .map(|trace_artifact| Json(trace_artifact.into()))
            .map_err(Self::map_frigg_error);
        let provenance_result = self
            .record_provenance_blocking(
                "playbook_run",
                None,
                json!({
                    "playbook_id": playbook_id,
                    "step_count": step_count,
                    "step_tools": step_tools,
                }),
                json!({
                    "resource_budgets": budget_metadata["resource_budgets"].clone(),
                    "resource_usage": budget_metadata["resource_usage"].clone(),
                }),
                &result,
            )
            .await;
        self.finalize_with_provenance_timed(
            "playbook_run",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    /// Reruns the playbook and returns the new trace. A mismatch is a diff, not a tool error.
    pub(super) async fn playbook_replay_impl(
        &self,
        params: PlaybookReplayParams,
    ) -> Result<Json<PlaybookReplayResponse>, ErrorData> {
        let started_at = Instant::now();
        let playbook_id = Self::bounded_text(&params.playbook.playbook_id);
        let step_count = params.playbook.steps.len();
        let step_tools = params
            .playbook
            .steps
            .iter()
            .map(|step| step.tool_name.clone())
            .collect::<Vec<_>>();
        let expected_trace_schema =
            Self::bounded_text(&params.expected_trace_artifact.trace_schema);
        let expected_step_count = params.expected_trace_artifact.step_count;
        let (playbook, expected_trace_artifact) = params.into_internal();
        let harness = DeepSearchHarness::new(self.clone());
        let internal_result = harness
            .replay_and_diff(&playbook, &expected_trace_artifact)
            .await;
        let budget_metadata = internal_result
            .as_ref()
            .ok()
            .map(|replay| Self::playbook_budget_metadata_from_trace(&replay.replayed))
            .unwrap_or_else(|| json!({ "resource_budgets": [], "resource_usage": [] }));
        let result: Result<Json<PlaybookReplayResponse>, ErrorData> = internal_result
            .map(|replay| Json(replay.into()))
            .map_err(Self::map_frigg_error);
        let provenance_result = self
            .record_provenance_blocking(
                "playbook_replay",
                None,
                json!({
                    "playbook_id": playbook_id,
                    "step_count": step_count,
                    "step_tools": step_tools,
                    "expected_trace_schema": expected_trace_schema,
                    "expected_step_count": expected_step_count,
                }),
                json!({
                    "matches": result.as_ref().ok().map(|response| response.0.matches),
                    "diff": result
                        .as_ref()
                        .ok()
                        .and_then(|response| response.0.diff.as_ref().map(|diff| Self::bounded_text(diff))),
                    "resource_budgets": budget_metadata["resource_budgets"].clone(),
                    "resource_usage": budget_metadata["resource_usage"].clone(),
                }),
                &result,
            )
            .await;
        self.finalize_with_provenance_timed(
            "playbook_replay",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    /// Links claims to successful steps in the supplied trace without rereading live files.
    /// A missing or blank answer uses the extracted claims.
    pub(super) async fn playbook_compose_citations_impl(
        &self,
        params: PlaybookComposeCitationsParams,
    ) -> Result<Json<PlaybookComposeCitationsResponse>, ErrorData> {
        let started_at = Instant::now();
        let playbook_id = Self::bounded_text(&params.trace_artifact.playbook_id);
        let trace_schema = Self::bounded_text(&params.trace_artifact.trace_schema);
        let step_count = params.trace_artifact.step_count;
        let answer = params.answer;
        let answer_supplied = answer
            .as_ref()
            .map(|candidate| !candidate.trim().is_empty())
            .unwrap_or(false);

        let trace_artifact = params.trace_artifact.into();
        let budget_metadata = Self::playbook_budget_metadata_from_trace(&trace_artifact);
        let result: Result<Json<PlaybookComposeCitationsResponse>, ErrorData> =
            DeepSearchHarness::compose_citation_payload(
                &trace_artifact,
                answer.unwrap_or_default(),
            )
            .map(|citation_payload| Json(citation_payload.into()))
            .map_err(Self::map_frigg_error);
        let provenance_result = self
            .record_provenance_blocking(
                "playbook_compose_citations",
                None,
                json!({
                    "playbook_id": playbook_id,
                    "trace_schema": trace_schema,
                    "step_count": step_count,
                    "answer_supplied": answer_supplied,
                }),
                json!({
                    "claims_count": result
                        .as_ref()
                        .ok()
                        .map(|response| response.0.citation_payload.claims.len()),
                    "citations_count": result
                        .as_ref()
                        .ok()
                        .map(|response| response.0.citation_payload.citations.len()),
                    "resource_budgets": budget_metadata["resource_budgets"].clone(),
                    "resource_usage": budget_metadata["resource_usage"].clone(),
                }),
                &result,
            )
            .await;
        self.finalize_with_provenance_timed(
            "playbook_compose_citations",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    fn playbook_budget_metadata_from_trace(trace: &DeepSearchTraceArtifact) -> Value {
        let mut resource_budgets = Vec::new();
        let mut resource_usage = Vec::new();

        for step in &trace.steps {
            let DeepSearchTraceOutcome::Ok { response_json } = &step.outcome else {
                continue;
            };
            let (step_budgets, step_usage) = serde_json::from_str::<Value>(response_json)
                .ok()
                .and_then(|response| {
                    response
                        .get("metadata")
                        .and_then(Value::as_object)
                        .map(|metadata| {
                            (
                                metadata
                                    .get("resource_budgets")
                                    .cloned()
                                    .unwrap_or_else(|| Value::Array(Vec::new())),
                                metadata
                                    .get("resource_usage")
                                    .cloned()
                                    .unwrap_or_else(|| Value::Object(serde_json::Map::new())),
                            )
                        })
                })
                .unwrap_or_else(|| {
                    (
                        Value::Array(Vec::new()),
                        Value::Object(serde_json::Map::new()),
                    )
                });

            resource_budgets.push(json!({
                "step_id": step.step_id,
                "tool_name": step.tool_name,
                "resource_budgets": step_budgets,
            }));
            resource_usage.push(json!({
                "step_id": step.step_id,
                "tool_name": step.tool_name,
                "resource_usage": step_usage,
            }));
        }

        json!({
            "resource_budgets": resource_budgets,
            "resource_usage": resource_usage,
        })
    }
}
