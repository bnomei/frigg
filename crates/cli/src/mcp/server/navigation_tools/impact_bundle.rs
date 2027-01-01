//! Build an `impact_bundle` around one selected symbol and its repository.
//! References, callers and implementations share a SCIP graph. Test mentions are
//! literal text matches and do not establish that a test calls the selected symbol.

use super::*;
use crate::mcp::server::navigation_precise::KOTLIN_DELEGATE_CHECK;
use crate::mcp::types::{
    FindImplementationsParams, FindReferencesParams, ImpactBundleParams, ImpactBundleResponse,
    ImpactProofRowTarget, ImpactProofTarget, ImpactSection, ImpactSectionExecution,
    ImpactSectionResult, ImpactSectionRows, ImpactSectionTrust, IncomingCallsParams,
    NextActionOrigin, NextActionRole, NextActionTarget, ReadMatchParams, ReplayOriginTarget,
    ResultCompleteness, ResultIncompleteReason, ResultUnit, SearchPatternType, SearchSymbolParams,
    SearchSymbolPathClass, SearchSymbolResponse, SearchTextParams, WorkspaceParams,
    canonical_next_action,
};

// A bundle carries up to five child pages, with navigation rows also in the top-level arrays.
const SECTION_LIMIT: usize = 24;

fn unavailable_section(unit: ResultUnit) -> ResultCompleteness {
    ResultCompleteness::try_new(
        unit,
        0,
        None,
        false,
        false,
        Vec::new(),
        vec![ResultIncompleteReason::NavigationUnavailable],
        None,
    )
    .expect("unavailable impact section completeness is valid")
}

/// Mark each section as not run rather than reporting zero matches or partial coverage.
fn unresolved_impact_sections() -> Vec<ImpactSectionResult> {
    [
        (ImpactSection::Symbol, ImpactSectionRows::Symbol(Vec::new())),
        (
            ImpactSection::Reference,
            ImpactSectionRows::Reference(Vec::new()),
        ),
        (
            ImpactSection::IncomingCall,
            ImpactSectionRows::IncomingCall(Vec::new()),
        ),
        (
            ImpactSection::Implementation,
            ImpactSectionRows::Implementation(Vec::new()),
        ),
        (
            ImpactSection::TestMention,
            ImpactSectionRows::TestMention(Vec::new()),
        ),
    ]
    .into_iter()
    .map(|(section, rows)| {
        ImpactSectionResult::new(
            section,
            ImpactSectionExecution::NotRunTargetUnresolved,
            None,
            None,
            None,
            rows,
            Vec::new(),
        )
        .expect("unresolved impact section is internally consistent")
    })
    .collect()
}

impl FriggMcpServer {
    fn impact_without_symbol(
        &self,
        symbol: String,
        path_class: SearchSymbolPathClass,
        target_selection: Option<NavigationTargetSelectionSummary>,
        mut recovery: RecoveryFields,
    ) -> Json<ImpactBundleResponse> {
        self.validate_recovery_actions(&mut recovery);
        Json(ImpactBundleResponse {
            symbol,
            path_class: path_class.as_str().to_owned(),
            target_selection,
            summary: ImpactBundleResponse::compute_summary(
                &[],
                &[],
                &[],
                &[],
                NavigationMode::UnavailableNoPrecise,
                NavigationMode::UnavailableNoPrecise,
                None,
                false,
            ),
            sections: unresolved_impact_sections(),
            proof_targets: Vec::new(),
            symbols: Vec::new(),
            symbols_completeness: unavailable_section(ResultUnit::Symbol),
            symbols_result_handle: None,
            references: Vec::new(),
            references_completeness: unavailable_section(ResultUnit::Reference),
            references_result_handle: None,
            references_mode: NavigationMode::UnavailableNoPrecise,
            incoming_calls: Vec::new(),
            incoming_calls_completeness: unavailable_section(ResultUnit::IncomingCall),
            incoming_calls_result_handle: None,
            incoming_calls_mode: NavigationMode::UnavailableNoPrecise,
            implementations: Vec::new(),
            implementations_completeness: None,
            implementations_result_handle: None,
            implementations_mode: None,
            implementations_included: false,
            completeness: unavailable_section(ResultUnit::ImpactSection),
            recovery,
        })
    }

    /// Apply the path class to name lookup, never to an issued target. Each
    /// included section retains its own completeness and any result handle.
    pub(in crate::mcp::server) async fn impact_bundle_impl(
        &self,
        mut params: ImpactBundleParams,
    ) -> Result<Json<ImpactBundleResponse>, ErrorData> {
        let direct_symbol = (!params.symbol.trim().is_empty()).then_some(params.symbol.as_str());
        Self::validate_navigation_target_inputs(
            params.target.as_ref(),
            direct_symbol,
            None,
            None,
            None,
        )?;
        params.repository_id = self.navigation_target_repository_hint(
            params.target.as_ref(),
            params.repository_id.as_deref(),
        )?;
        let execution_context =
            self.read_only_tool_execution_context("impact_bundle", params.repository_id.clone());
        // An issued target needs no legacy symbol and must not be overridden by a name.
        let (resolved_target, target_corpora) = if let Some(target) = params.target.as_ref() {
            let server = self.clone();
            let target = target.clone();
            let repository_id = params.repository_id.clone();
            Self::run_blocking_task("impact_bundle", move || {
                let corpora = server.collect_repository_symbol_corpora(repository_id.as_deref())?;
                let resolved_target = server.resolve_navigation_request(
                    &corpora,
                    Some(&target),
                    None,
                    None,
                    None,
                    None,
                    repository_id.as_deref(),
                )?;
                Ok::<_, ErrorData>((Some(resolved_target), corpora))
            })
            .await??
        } else {
            (None, Vec::new())
        };
        let symbol = resolved_target
            .as_ref()
            .map(|target| target.symbol_query.clone())
            .unwrap_or_else(|| params.symbol.trim().to_owned());
        if symbol.is_empty() {
            let mut recovery = RecoveryFields {
                error_code: Some("MISSING_SYMBOL".to_owned()),
                message: Some("impact_bundle requires a non-empty symbol.".to_owned()),
                correction_hint: Some(
                    "Pass symbol=<name> (runtime code comes first by default, then all files)."
                        .to_owned(),
                ),
                related_tools: vec![
                    "search_symbol".to_owned(),
                    "find_references".to_owned(),
                    "incoming_calls".to_owned(),
                ],
                zero_hit_reason: Some(ZeroHitReason::QueryMiss),
                ..RecoveryFields::default()
            };
            // Offer workspace inspection rather than a retry with a guessed symbol.
            recovery.set_next_actions([canonical_next_action(
                "impact-workspace",
                NextActionRole::Diagnose,
                0,
                NextActionTarget::Workspace(WorkspaceParams {
                    repository_id: params.repository_id.clone(),
                    ..WorkspaceParams::default()
                }),
                "inspect the active workspace before supplying an exact impact symbol",
            )]);
            return Ok(self.impact_without_symbol(
                symbol,
                SearchSymbolPathClass::Runtime,
                None,
                recovery,
            ));
        }

        let mut path_class = params.path_class.unwrap_or(SearchSymbolPathClass::Runtime);
        let legacy_selection = if params.target.is_none() {
            let server = self.clone();
            let symbol = symbol.clone();
            let repository_id = params.repository_id.clone();
            let is_default = params.path_class.is_none();
            let (used_path_class, selection, corpora) =
                Self::run_blocking_task("impact_bundle", move || {
                    let corpora =
                        server.collect_repository_symbol_corpora(repository_id.as_deref())?;
                    let select = |path_class| {
                        Self::resolve_navigation_symbol_request_with_path_class(
                            &corpora,
                            &symbol,
                            path_class,
                            repository_id.as_deref(),
                        )
                    };
                    let mut selection = select(path_class);
                    // Only the default filter may widen to include unclassified source paths.
                    if is_default && selection.is_err() {
                        path_class = SearchSymbolPathClass::Any;
                        selection = select(path_class);
                    }
                    // A tie is a selection requiring disambiguation, not a miss.
                    Ok::<_, ErrorData>((path_class, selection.ok(), corpora))
                })
                .await??;
            path_class = used_path_class;
            selection.map(|selection| (selection, corpora))
        } else {
            None
        };
        let is_selected = resolved_target.is_some() || legacy_selection.is_some();
        let path_class_label = match path_class {
            SearchSymbolPathClass::Runtime => "runtime",
            SearchSymbolPathClass::Project => "project",
            SearchSymbolPathClass::Support => "support",
            SearchSymbolPathClass::Any => "any",
        }
        .to_owned();

        let mut actions = Vec::new();
        let mut next_page = |target: NextActionTarget| {
            let tool = target.tool_name();
            actions.push(canonical_next_action(
                format!("impact-more-{tool}"),
                NextActionRole::Retry,
                0,
                target,
                format!("continue the {tool} section with the same scope"),
            ));
        };
        let symbols_response = if let Some(resolved_target) = resolved_target.as_ref() {
            let NavigationTargetSelection::Resolved(target) = &resolved_target.selection else {
                // A valid result coordinate can point at an unresolved or external name.
                // Report that selection without searching for a namesake or running children.
                let selection = Self::navigation_target_selection_summary_for_selection(
                    &target_corpora,
                    &symbol,
                    &resolved_target.selection,
                    resolved_target.resolution_source,
                );
                let recovery = Self::navigation_zero_hit_recovery(
                    "impact_bundle",
                    NavigationMode::UnavailableNoPrecise,
                    Some(&selection),
                    None,
                );
                return Ok(self.impact_without_symbol(
                    symbol,
                    path_class,
                    Some(selection),
                    recovery,
                ));
            };
            let candidate = &target.candidate;
            let path = Self::relative_display_path(&candidate.root, &candidate.symbol.path);
            let symbol = SymbolMatch {
                match_id: None,
                target_ref: None,
                stable_symbol_id: Some(candidate.id.clone()),
                repository_id: candidate.repository_id.clone(),
                symbol: candidate.symbol.name.clone(),
                kind: candidate.kind.clone(),
                path,
                line: candidate.symbol.line,
                column: (candidate.symbol.span.start_column > 0)
                    .then_some(candidate.symbol.span.start_column),
                excerpt: Some(Self::symbol_excerpt(
                    &candidate.kind,
                    &candidate.symbol.name,
                )),
                path_class: Some(candidate.path_class.to_owned()),
                container: None,
                signature: None,
            };
            self.present_search_symbol_response(
                SearchSymbolResponse {
                    matches: vec![symbol],
                    completeness: ResultCompleteness::try_new(
                        ResultUnit::Symbol,
                        1,
                        Some(1),
                        true,
                        false,
                        Vec::new(),
                        Vec::new(),
                        None,
                    )
                    .expect("exact target symbol completeness is valid"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    latency_class: None,
                    metadata: None,
                    note: None,
                    recovery: RecoveryFields::default(),
                },
                params.response_mode,
                None,
                &target_corpora,
            )
        } else {
            let mut lookup = SearchSymbolParams {
                query: symbol.clone(),
                repository_id: params.repository_id.clone(),
                path_class: if is_selected {
                    Some(path_class)
                } else {
                    params.path_class
                },
                path_regex: None,
                limit: Some(SECTION_LIMIT),
                continuation: None,
                response_mode: params.response_mode,
            };
            let response = self.search_symbol_impl(lookup.clone()).await?.0;
            if let Some(token) = &response.completeness.continuation {
                lookup.continuation = Some(token.clone());
                next_page(NextActionTarget::SearchSymbol(lookup));
            }
            response
        };

        // Similar names are suggestions, not targets for downstream queries.
        if symbols_response.matches.is_empty() || !is_selected {
            let mut recovery = symbols_response.recovery;
            if recovery.is_empty() {
                recovery = RecoveryFields::for_zero_hit(ZeroHitInput {
                    tool: "impact_bundle",
                    query: Some(symbol.as_str()),
                    pattern_type_is_literal: None,
                    scope: None,
                    index: None,
                    reason_override: None,
                });
            }
            if recovery.next_actions.is_empty() {
                recovery.set_next_actions([
                    canonical_next_action(
                        "impact-symbol-retry",
                        NextActionRole::Retry,
                        0,
                        NextActionTarget::SearchSymbol(SearchSymbolParams {
                            query: symbol.clone(),
                            repository_id: params.repository_id.clone(),
                            path_class: params.path_class,
                            path_regex: None,
                            limit: None,
                            continuation: None,
                            response_mode: params.response_mode,
                        }),
                        "retry exact symbol lookup with the requested impact scope",
                    ),
                    canonical_next_action(
                        "impact-text-fallback",
                        NextActionRole::VerifyExact,
                        1,
                        NextActionTarget::SearchText(SearchTextParams {
                            query: symbol.clone(),
                            repository_id: params.repository_id.clone(),
                            ..SearchTextParams::default()
                        }),
                        "textual fallback when the symbol index has no matching target",
                    ),
                ]);
            }
            if !actions.is_empty() {
                actions.append(&mut recovery.next_actions);
                recovery.set_next_actions(actions);
            }
            self.validate_recovery_actions(&mut recovery);
            let provenance_result = self
                .record_provenance_blocking(
                    "impact_bundle",
                    execution_context.repository_hint.as_deref(),
                    json!({
                        "symbol": Self::bounded_text(&symbol),
                        "path_class": path_class_label,
                        "repository_id": execution_context.repository_hint,
                    }),
                    json!({
                        "symbols_count": symbols_response.matches.len(),
                        "references_count": 0,
                        "incoming_calls_count": 0,
                        "implementations_included": false,
                    }),
                    &Ok::<(), ErrorData>(()),
                )
                .await;
            let references_completeness = unavailable_section(ResultUnit::Reference);
            let incoming_calls_completeness = unavailable_section(ResultUnit::IncomingCall);
            let completeness = ImpactBundleResponse::aggregate_completeness(&[
                &symbols_response.completeness,
                &references_completeness,
                &incoming_calls_completeness,
            ]);
            let response = ImpactBundleResponse {
                symbol,
                path_class: path_class_label,
                target_selection: None,
                summary: ImpactBundleResponse::compute_summary(
                    &symbols_response.matches,
                    &[],
                    &[],
                    &[],
                    NavigationMode::UnavailableNoPrecise,
                    NavigationMode::UnavailableNoPrecise,
                    None,
                    false,
                ),
                sections: unresolved_impact_sections(),
                proof_targets: Vec::new(),
                symbols: symbols_response.matches,
                symbols_completeness: symbols_response.completeness,
                symbols_result_handle: symbols_response.result_handle,
                references: Vec::new(),
                references_completeness,
                references_result_handle: None,
                references_mode: NavigationMode::UnavailableNoPrecise,
                incoming_calls: Vec::new(),
                incoming_calls_completeness,
                incoming_calls_result_handle: None,
                incoming_calls_mode: NavigationMode::UnavailableNoPrecise,
                implementations: Vec::new(),
                implementations_completeness: None,
                implementations_result_handle: None,
                implementations_mode: None,
                implementations_included: false,
                completeness,
                recovery,
            }
            .with_computed_summary();
            return self.finalize_read_only_tool(
                &execution_context,
                Ok(Json(response)),
                provenance_result,
            );
        }

        if let Some((resolved_legacy_target, corpora)) = legacy_selection.as_ref()
            && matches!(
                &resolved_legacy_target.selection,
                NavigationTargetSelection::DisambiguationRequired(_)
            )
        {
            let target_selection = Self::navigation_target_selection_summary_for_selection(
                corpora,
                &resolved_legacy_target.symbol_query,
                &resolved_legacy_target.selection,
                resolved_legacy_target.resolution_source,
            );
            let mut recovery = RecoveryFields::default();
            recovery.set_next_actions(actions);
            self.validate_recovery_actions(&mut recovery);
            let references_completeness = unavailable_section(ResultUnit::Reference);
            let incoming_calls_completeness = unavailable_section(ResultUnit::IncomingCall);
            let completeness = ImpactBundleResponse::aggregate_completeness(&[
                &symbols_response.completeness,
                &references_completeness,
                &incoming_calls_completeness,
            ]);
            return Ok(Json(
                ImpactBundleResponse {
                    symbol,
                    path_class: path_class_label,
                    target_selection: Some(target_selection),
                    summary: ImpactBundleResponse::compute_summary(
                        &symbols_response.matches,
                        &[],
                        &[],
                        &[],
                        NavigationMode::UnavailableNoPrecise,
                        NavigationMode::UnavailableNoPrecise,
                        None,
                        false,
                    ),
                    sections: unresolved_impact_sections(),
                    proof_targets: Vec::new(),
                    symbols: symbols_response.matches,
                    symbols_completeness: symbols_response.completeness,
                    symbols_result_handle: symbols_response.result_handle,
                    references: Vec::new(),
                    references_completeness,
                    references_result_handle: None,
                    references_mode: NavigationMode::UnavailableNoPrecise,
                    incoming_calls: Vec::new(),
                    incoming_calls_completeness,
                    incoming_calls_result_handle: None,
                    incoming_calls_mode: NavigationMode::UnavailableNoPrecise,
                    implementations: Vec::new(),
                    implementations_completeness: None,
                    implementations_result_handle: None,
                    implementations_mode: None,
                    implementations_included: false,
                    completeness,
                    recovery,
                }
                .with_computed_summary(),
            ));
        }

        let resolved_child_target = resolved_target
            .as_ref()
            .or(legacy_selection.as_ref().map(|(target, _)| target))
            .and_then(|resolved_target| match &resolved_target.selection {
                NavigationTargetSelection::Resolved(target) => {
                    Some((resolved_target.clone(), target.clone()))
                }
                _ => None,
            });
        let (selected_symbol, (mut child_target, target)) = resolved_child_target
            .and_then(|child| {
                let candidate = &child.1.candidate;
                let selected_symbol = symbols_response.matches.iter().find(|matched| {
                    matched.repository_id == candidate.repository_id
                        && matched.stable_symbol_id.as_ref() == Some(&candidate.id)
                })?;
                Some((selected_symbol.clone(), child))
            })
            .ok_or_else(|| {
                Self::target_not_found(
                    "TARGET_NOT_FOUND",
                    "resolved impact target is absent from the selected symbol rows",
                    "Issue a fresh exact symbol result before composing impact.",
                )
            })?;
        let target_selection = Self::navigation_target_selection_summary_for_resolved(
            &child_target.symbol_query,
            &target,
            child_target.resolution_source,
        );
        let selected_repository_id = Some(selected_symbol.repository_id.clone());
        let selected_path = Some(selected_symbol.path.clone());
        let selected_line = Some(selected_symbol.line);
        let selected_column = selected_symbol.column;
        let target_mode = params.target.is_some();

        // Pin one graph so a concurrent rebuild cannot change precision between sections.
        let server = self.clone();
        let precise_graph = Self::run_blocking_task("impact_bundle", move || {
            let budgets = server.find_references_resource_budgets();
            server.precise_graph_for_corpus(&target.corpus, budgets)
        })
        .await??;
        child_target.precise_graph = Some(precise_graph);
        let child_target = Some(child_target);

        let mut references = FindReferencesParams {
            target: params.target.clone(),
            repository_id: selected_repository_id.clone(),
            path: (!target_mode).then(|| selected_path.clone()).flatten(),
            line: (!target_mode).then_some(selected_line).flatten(),
            column: (!target_mode).then_some(selected_column).flatten(),
            include_definition: Some(false),
            limit: Some(SECTION_LIMIT),
            response_mode: params.response_mode,
            ..Default::default()
        };
        let mut incoming = IncomingCallsParams {
            target: references.target.clone(),
            repository_id: references.repository_id.clone(),
            path: references.path.clone(),
            line: references.line,
            column: references.column,
            limit: Some(SECTION_LIMIT),
            response_mode: params.response_mode,
            ..Default::default()
        };
        let references_response = self
            .find_references_for_resolved_target_impl(references.clone(), child_target.clone())
            .await?
            .0;
        if let Some(token) = &references_response.completeness.continuation {
            references.continuation = Some(token.clone());
            next_page(NextActionTarget::FindReferences(references));
        }
        let incoming_response = self
            .incoming_calls_for_resolved_target_impl(incoming.clone(), child_target.clone())
            .await?
            .0;
        if let Some(token) = &incoming_response.completeness.continuation {
            incoming.continuation = Some(token.clone());
            next_page(NextActionTarget::IncomingCalls(incoming));
        }

        let primary_kind = selected_symbol.kind.to_ascii_lowercase();
        let kind_wants_impls = primary_kind.contains("trait")
            || primary_kind.contains("interface")
            || primary_kind == "protocol";
        let include_implementations =
            params.include_implementations.unwrap_or(false) || kind_wants_impls;

        let (
            implementations,
            implementations_completeness,
            implementations_result_handle,
            implementations_mode,
        ) = if include_implementations {
            let mut lookup = FindImplementationsParams {
                target: params.target.clone(),
                repository_id: selected_repository_id.clone(),
                path: (!target_mode).then(|| selected_path.clone()).flatten(),
                line: (!target_mode).then_some(selected_line).flatten(),
                column: (!target_mode).then_some(selected_column).flatten(),
                limit: Some(SECTION_LIMIT),
                response_mode: params.response_mode,
                ..Default::default()
            };
            let impl_response = self
                .find_implementations_for_resolved_target_impl(lookup.clone(), child_target)
                .await?
                .0;
            if let Some(token) = &impl_response.completeness.continuation {
                lookup.continuation = Some(token.clone());
                next_page(NextActionTarget::FindImplementations(lookup));
            }
            (
                impl_response.matches,
                Some(impl_response.completeness),
                impl_response.result_handle,
                Some(impl_response.mode),
            )
        } else {
            (Vec::new(), None, None, None)
        };

        let test_response = if params.includes_test_mentions() {
            let mut lookup = SearchTextParams {
                query: symbol.clone(),
                repository_id: selected_repository_id.clone(),
                path_regex: Some(TEST_MENTION_PATH.as_str().to_owned()),
                pattern_type: Some(SearchPatternType::Literal),
                limit: Some(SECTION_LIMIT),
                response_mode: params.response_mode,
                ..Default::default()
            };
            let response = self.search_text_impl(lookup.clone()).await?.0;
            if let Some(token) = &response.completeness.continuation {
                lookup.continuation = Some(token.clone());
                next_page(NextActionTarget::SearchText(lookup));
            }
            Some(response)
        } else {
            None
        };

        if !include_implementations {
            let implementation_params = match selected_symbol.target_ref.clone() {
                Some(target) => FindImplementationsParams {
                    target: Some(target),
                    response_mode: params.response_mode,
                    ..FindImplementationsParams::default()
                },
                None => FindImplementationsParams {
                    target: None,
                    symbol: Some(symbol.clone()),
                    repository_id: selected_repository_id.clone(),
                    path: selected_path.clone(),
                    line: selected_line,
                    column: selected_column,
                    include_follow_up_structural: None,
                    limit: None,
                    continuation: None,
                    response_mode: params.response_mode,
                },
            };
            actions.push(canonical_next_action(
                "impact-implementations",
                NextActionRole::ResolveTarget,
                0,
                NextActionTarget::FindImplementations(implementation_params),
                "include implementations for the exact selected impact target",
            ));
        }
        let mut add_proofs = |section: ImpactSection,
                              handle: Option<&String>,
                              rows: Vec<(Option<String>, Option<crate::mcp::types::TargetRef>)>,
                              label: &str| {
            let mut proofs: Vec<ImpactProofTarget> = Vec::new();
            let mut order = 1u16;
            for (index, (match_id, target_ref)) in rows.into_iter().enumerate() {
                let (
                    Some(result_handle),
                    Some(match_id),
                    Some(crate::mcp::types::TargetRef::ResultMatch {
                        result_handle: target_handle,
                        match_id: target_match_id,
                        target_scope,
                    }),
                ) = (handle, match_id, target_ref)
                else {
                    continue;
                };
                if result_handle != &target_handle || match_id != target_match_id {
                    continue;
                }
                // One proof action reads every row with the same match ID.
                if let Some(proof) = proofs
                    .iter()
                    .find(|proof| proof.target.match_id == match_id)
                {
                    proofs.push(proof.clone());
                    continue;
                }
                // Give each section a first proof before spending the action budget on seconds.
                let action = canonical_next_action(
                    format!("impact-{label}-proof-{index}"),
                    NextActionRole::ProofRead,
                    order,
                    NextActionTarget::ReadMatch(ReadMatchParams {
                        result_handle: result_handle.clone(),
                        match_id: match_id.clone(),
                        before: None,
                        after: None,
                        presentation_mode: None,
                        include_context_efficiency: None,
                        origin: Some(NextActionOrigin(ReplayOriginTarget::ImpactBundle(
                            params.clone(),
                        ))),
                    }),
                    format!("proof-read this exact {label} row from the impact bundle"),
                );
                let proof = ImpactProofTarget::new(
                    section,
                    ImpactProofRowTarget::new(result_handle.clone(), match_id, target_scope)
                        .expect("bound result-match identities are non-empty"),
                    action.id.clone(),
                )
                .expect("canonical proof actions have ids");
                actions.push(action);
                order = order.saturating_add(1);
                proofs.push(proof);
            }
            proofs
        };
        let symbol_proofs = add_proofs(
            ImpactSection::Symbol,
            symbols_response.result_handle.as_ref(),
            symbols_response
                .matches
                .iter()
                .map(|row| (row.match_id.clone(), row.target_ref.clone()))
                .collect(),
            "symbol",
        );
        let reference_proofs = add_proofs(
            ImpactSection::Reference,
            references_response.result_handle.as_ref(),
            references_response
                .matches
                .iter()
                .map(|row| (row.match_id.clone(), row.target_ref.clone()))
                .collect(),
            "reference",
        );
        let incoming_proofs = add_proofs(
            ImpactSection::IncomingCall,
            incoming_response.result_handle.as_ref(),
            incoming_response
                .matches
                .iter()
                .map(|row| (row.match_id.clone(), row.target_ref.clone()))
                .collect(),
            "incoming-call",
        );
        let implementation_proofs = add_proofs(
            ImpactSection::Implementation,
            implementations_result_handle.as_ref(),
            implementations
                .iter()
                .map(|row| (row.match_id.clone(), row.target_ref.clone()))
                .collect(),
            "implementation",
        );
        let test_proofs = test_response
            .as_ref()
            .map(|response| {
                add_proofs(
                    ImpactSection::TestMention,
                    response.result_handle.as_ref(),
                    response
                        .matches
                        .iter()
                        .map(|row| (row.match_id.clone(), row.target_ref.clone()))
                        .collect(),
                    "test-mention",
                )
            })
            .unwrap_or_default();
        let mut recovery = RecoveryFields::default();
        let used = [&references_response.recovery, &incoming_response.recovery];
        if used.iter().any(|used| used.announces_index()) {
            recovery.announce_index(false);
        } else if used.iter().any(|used| used.announces_precise_data()) {
            recovery.announce_precise_data(false);
        }
        // Both sections can offer the same delegate check. Keep one search, not a proof row.
        if let Some(check) = used
            .iter()
            .flat_map(|child| &child.next_actions)
            .find(|action| action.id.0 == KOTLIN_DELEGATE_CHECK)
        {
            actions.push(check.clone());
        }
        recovery.set_next_actions(actions);
        if used.iter().any(|used| used.announces_missing_index()) {
            let symbols = symbols_response.matches.iter();
            let ids = symbols.map(|symbol| symbol.repository_id.as_str());
            self.announce_if_not_indexed(&mut recovery, ids, false);
        }
        if let Some(tests) = &test_response {
            recovery.correction_hint.get_or_insert_with(|| {
                let guidance = "test_mention searches test paths only and includes substrings. Use search_text with word=true for whole names or to check inline tests in other files.";
                if tests.matches.is_empty() {
                    return guidance.to_owned();
                }
                let overlaps = tests.matches.iter().filter(|hit| {
                    references_response.matches.iter().any(|reference| {
                        reference.line == hit.line
                            && reference.column == hit.column
                            && reference.path == hit.path
                            && reference.repository_id == hit.repository_id
                            && matches!(reference.precision.as_deref(), Some("precise" | "precise_partial"))
                    })
                }).count();
                format!("Test mentions at precise reference locations on this page: {overlaps}/{}. {guidance}", tests.matches.len())
            });
        }
        self.validate_recovery_actions(&mut recovery);

        let symbols_completeness = symbols_response.completeness.clone();
        let references_completeness = references_response.completeness.clone();
        let incoming_calls_completeness = incoming_response.completeness.clone();
        let resolution_source = target_selection.resolution_source;
        let test_mentions = test_response
            .as_ref()
            .map(|response| response.matches.clone())
            .unwrap_or_default();
        let test_mentions_completeness = test_response
            .as_ref()
            .map(|response| response.completeness.clone());
        let test_mentions_result_handle = test_response
            .as_ref()
            .and_then(|response| response.result_handle.clone());
        let mut impact_sections = vec![
            ImpactSectionResult::new(
                ImpactSection::Symbol,
                ImpactSectionExecution::Included,
                Some(ImpactSectionTrust::ResolvedTarget { resolution_source }),
                Some(symbols_completeness.clone()),
                symbols_response.result_handle.clone(),
                ImpactSectionRows::Symbol(symbols_response.matches.clone()),
                symbol_proofs,
            )
            .expect("resolved symbol section is internally consistent"),
            ImpactSectionResult::new(
                ImpactSection::Reference,
                ImpactSectionExecution::Included,
                Some(ImpactSectionTrust::Navigation {
                    mode: references_response.mode,
                }),
                Some(references_completeness.clone()),
                references_response.result_handle.clone(),
                ImpactSectionRows::Reference(references_response.matches.clone()),
                reference_proofs,
            )
            .expect("reference section is internally consistent"),
            ImpactSectionResult::new(
                ImpactSection::IncomingCall,
                ImpactSectionExecution::Included,
                Some(ImpactSectionTrust::Navigation {
                    mode: incoming_response.mode,
                }),
                Some(incoming_calls_completeness.clone()),
                incoming_response.result_handle.clone(),
                ImpactSectionRows::IncomingCall(incoming_response.matches.clone()),
                incoming_proofs,
            )
            .expect("incoming-call section is internally consistent"),
        ];
        impact_sections.push(if include_implementations {
            ImpactSectionResult::new(
                ImpactSection::Implementation,
                ImpactSectionExecution::Included,
                Some(ImpactSectionTrust::Navigation {
                    mode: implementations_mode.expect("included implementations have a mode"),
                }),
                implementations_completeness.clone(),
                implementations_result_handle.clone(),
                ImpactSectionRows::Implementation(implementations.clone()),
                implementation_proofs,
            )
            .expect("implementation section is internally consistent")
        } else {
            ImpactSectionResult::new(
                ImpactSection::Implementation,
                ImpactSectionExecution::OmittedByPolicy,
                None,
                None,
                None,
                ImpactSectionRows::Implementation(Vec::new()),
                Vec::new(),
            )
            .expect("omitted implementation section is internally consistent")
        });
        impact_sections.push(
            if let Some(completeness) = test_mentions_completeness.clone() {
                ImpactSectionResult::new(
                    ImpactSection::TestMention,
                    ImpactSectionExecution::Included,
                    Some(ImpactSectionTrust::ExactLiteralText),
                    Some(completeness),
                    test_mentions_result_handle.clone(),
                    ImpactSectionRows::TestMention(test_mentions),
                    test_proofs,
                )
                .expect("test-mention section is internally consistent")
            } else {
                ImpactSectionResult::new(
                    ImpactSection::TestMention,
                    ImpactSectionExecution::OmittedByPolicy,
                    None,
                    None,
                    None,
                    ImpactSectionRows::TestMention(Vec::new()),
                    Vec::new(),
                )
                .expect("omitted test section is internally consistent")
            },
        );
        // Only advertise shortcuts that survived action normalization and router validation.
        // Keep every child row and its original handle even when the shortcut was cut.
        for section in &mut impact_sections {
            let count = section.proof_targets.len();
            section.proof_targets.retain(|proof| {
                recovery
                    .next_actions
                    .iter()
                    .any(|action| action.id == proof.action_id)
            });
            section.proof_targets_truncated = section.proof_targets.len() < count;
        }
        let included_completeness = impact_sections
            .iter()
            .filter(|section| section.execution == ImpactSectionExecution::Included)
            .filter_map(|section| section.completeness.as_ref())
            .collect::<Vec<_>>();
        let completeness = ImpactBundleResponse::aggregate_completeness(&included_completeness);
        let proof_targets = impact_sections
            .iter()
            .flat_map(|section| section.proof_targets.clone())
            .collect::<Vec<_>>();
        let response = ImpactBundleResponse {
            symbol: symbol.clone(),
            path_class: path_class_label,
            target_selection: Some(target_selection),
            summary: ImpactBundleResponse::compute_summary(
                &symbols_response.matches,
                &references_response.matches,
                &incoming_response.matches,
                &implementations,
                references_response.mode,
                incoming_response.mode,
                implementations_mode,
                include_implementations,
            ),
            sections: impact_sections,
            proof_targets,
            symbols: symbols_response.matches,
            symbols_completeness,
            symbols_result_handle: symbols_response.result_handle,
            references: references_response.matches,
            references_completeness,
            references_result_handle: references_response.result_handle,
            references_mode: references_response.mode,
            incoming_calls: incoming_response.matches,
            incoming_calls_completeness,
            incoming_calls_result_handle: incoming_response.result_handle,
            incoming_calls_mode: incoming_response.mode,
            implementations,
            implementations_completeness,
            implementations_result_handle,
            implementations_mode,
            implementations_included: include_implementations,
            completeness,
            recovery,
        };

        let provenance_result = self
            .record_provenance_blocking(
                "impact_bundle",
                execution_context.repository_hint.as_deref(),
                json!({
                    "symbol": Self::bounded_text(&symbol),
                    "path_class": response.path_class,
                    "repository_id": execution_context.repository_hint,
                    "include_implementations": include_implementations,
                    "selected_repository_id": selected_symbol.repository_id,
                    "selected_path": selected_symbol.path,
                    "selected_line": selected_symbol.line,
                    "selected_column": selected_symbol.column,
                }),
                json!({
                    "symbols_count": response.summary.symbols_count,
                    "references_count": response.summary.references_count,
                    "incoming_calls_count": response.summary.incoming_calls_count,
                    "implementations_count": response.summary.implementations_count,
                    "implementations_included": response.summary.implementations_included,
                }),
                &Ok::<(), ErrorData>(()),
            )
            .await;
        self.finalize_read_only_tool(&execution_context, Ok(Json(response)), provenance_result)
    }
}
