//! CLI `index` command: full or changed-only manifest rebuild across configured workspace roots.
//!
//! After each repository index completes, changed and deleted paths may trigger synchronous
//! SCIP precise-artifact generation when configured generators need refresh. Existing databases
//! remain authoritative for their sole repository partition, which lets a loaded portable cache
//! continue incrementally without creating a second partition from startup configuration.

use std::error::Error;
use std::time::Instant;

use frigg::domain::FriggError;
use frigg::indexer::{
    IndexMode, IndexProgressPhase, IndexProgressStatus, ManifestDiagnosticKind,
    index_repository_with_runtime_config_and_dirty_paths_and_progress_callback,
};
use frigg::mcp::FriggMcpServer;
use frigg::settings::{FriggConfig, SemanticRuntimeCredentials};
use frigg::storage::Storage;

use super::{CliPreciseGenerationCounters, precise_counter_fields, run_cli_precise_generation};
use crate::cli_runtime::storage_paths::ensure_storage_db_path_for_write;
use crate::cli_runtime::{
    CliOutput, OutputLevel, emit_index_plan_events, emit_index_progress_event, field,
    format_output_event_line, report_storage_failure, reported_error,
};

/// So many files that could not be read are named without `--verbose`.
const MAX_NAMED_FILES: usize = 10;

#[cfg(test)]
pub(crate) fn run_index_command(config: &FriggConfig, changed: bool) -> Result<(), Box<dyn Error>> {
    run_index_command_with_output(config, changed, false, &CliOutput::normal())
}

#[cfg(test)]
pub(crate) fn run_index_command_with_embedding_validation(
    config: &FriggConfig,
    changed: bool,
) -> Result<(), Box<dyn Error>> {
    run_index_command_with_output(config, changed, true, &CliOutput::normal())
}

/// Runs full or changed-only indexing for every configured repository and reports structured progress.
pub(crate) fn run_index_command_with_output(
    config: &FriggConfig,
    changed: bool,
    validate_embeddings: bool,
    output: &CliOutput,
) -> Result<(), Box<dyn Error>> {
    let repositories = config.repositories();
    let mode = if changed {
        IndexMode::ChangedOnly
    } else {
        IndexMode::Full
    };
    let mode_name = mode.as_str();
    let mut total_files_scanned = 0usize;
    let mut total_files_changed = 0usize;
    let mut total_files_deleted = 0usize;
    let mut total_diagnostics = 0usize;
    let mut total_walk_diagnostics = 0usize;
    let mut total_read_diagnostics = 0usize;
    let mut total_parse_diagnostics = 0usize;
    let mut total_duration_ms = 0u128;
    let mut total_without_precise_ms = 0u128;
    let precise_server = FriggMcpServer::new(config.clone());
    let mut total_precise = CliPreciseGenerationCounters::default();

    for repo in &repositories {
        let started_at = Instant::now();
        let root = match config.root_by_repository_id(&repo.repository_id.0) {
            Some(root) => root,
            None => {
                let message = format_output_event_line(
                    OutputLevel::Error,
                    "index",
                    "failed",
                    &[
                        field("status", "failed"),
                        field("mode", mode_name),
                        field("repo", &repo.repository_id.0),
                        field("error", "workspace root lookup failed"),
                    ],
                    None,
                );
                output.error_event(
                    "index",
                    "failed",
                    &[
                        field("status", "failed"),
                        field("mode", mode_name),
                        field("repo", &repo.repository_id.0),
                        field("error", "workspace root lookup failed"),
                    ],
                    None,
                )?;
                return Err(reported_error(message));
            }
        };
        let db_path = ensure_storage_db_path_for_write(root, "index")?;
        let storage = Storage::new(&db_path);

        if let Err(err) = storage.initialize() {
            report_storage_failure(
                output,
                "index",
                repositories.len(),
                &repo.repository_id.0,
                root,
                &db_path,
                &err,
            )?;
            return Err(reported_error(format!(
                "index failed mode={mode_name} repository_id={} root={} db={}: {err}",
                repo.repository_id.0,
                root.display(),
                db_path.display()
            )));
        }
        // Durable rows define the runtime partition after cache load; falling back to config is
        // valid only for a newly initialized database with no repository row yet.
        let repository_id = storage
            .sole_repository_id()?
            .unwrap_or_else(|| repo.repository_id.0.clone());
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let mut begun = Err("the index run made no plan".to_owned());

        let mut semantic_duration_ms = None;
        let summary =
            match index_repository_with_runtime_config_and_dirty_paths_and_progress_callback(
                &repository_id,
                root,
                &db_path,
                mode,
                &config.semantic_runtime,
                &SemanticRuntimeCredentials::from_process_env(),
                &[],
                |plan| {
                    begun = precise_server.begin_precise_generation(
                        &repository_id,
                        &plan.changed_paths,
                        &plan.deleted_paths,
                        Some(plan),
                        threads,
                    );
                    if output.wants_progress_events() {
                        emit_index_plan_events(*output, &repository_id, plan, &[])
                            .map_err(FriggError::from)
                    } else {
                        Ok(())
                    }
                },
                |event| {
                    if event.phase == IndexProgressPhase::SemanticRefresh
                        && event.status == IndexProgressStatus::Ok
                    {
                        semantic_duration_ms = event.duration_ms;
                    }
                    let _ = emit_index_progress_event(*output, event, &[]);
                },
            ) {
                Ok(summary) => summary,
                Err(err) => {
                    output.error_event(
                        "index",
                        "failed",
                        &[
                            field("status", "failed"),
                            field("mode", mode_name),
                            field("repos", repositories.len()),
                            field("repo", &repository_id),
                            field("db", db_path.display()),
                            field("error", &err),
                        ],
                        Some(&root.display().to_string()),
                    )?;
                    return Err(reported_error(format!(
                        "index failed mode={mode_name} repository_id={} root={} db={}: {err}",
                        repository_id,
                        root.display(),
                        db_path.display()
                    )));
                }
            };

        let storage_sanity = if validate_embeddings {
            storage.validate_embeddings()
        } else {
            storage.verify_runtime_readiness()
        };
        if let Err(err) = storage_sanity {
            report_storage_failure(
                output,
                "index",
                repositories.len(),
                &repository_id,
                root,
                &db_path,
                &err,
            )?;
            return Err(reported_error(format!(
                "index failed mode={mode_name} repository_id={} root={} db={}: {err}",
                repository_id,
                root.display(),
                db_path.display()
            )));
        }

        total_files_scanned += summary.files_scanned;
        total_files_changed += summary.files_changed;
        total_files_deleted += summary.files_deleted;
        let diagnostics_total = summary.diagnostics.total_count();
        let diagnostics_walk = summary
            .diagnostics
            .count_by_kind(ManifestDiagnosticKind::Walk);
        let diagnostics_read = summary
            .diagnostics
            .count_by_kind(ManifestDiagnosticKind::Read);
        let diagnostics_parse = summary
            .diagnostics
            .count_by_kind(ManifestDiagnosticKind::Parse);
        total_diagnostics += diagnostics_total;
        total_walk_diagnostics += diagnostics_walk;
        total_read_diagnostics += diagnostics_read;
        total_parse_diagnostics += diagnostics_parse;
        total_without_precise_ms += summary.duration_ms;

        if summary.semantic_refresh_mode.as_str() != "disabled"
            && summary.semantic_refresh_mode.as_str() != "reuse_existing"
            && !output.tui_enabled()
        {
            let mut semantic_fields = vec![
                field("status", "ok"),
                field("repo", &repository_id),
                field("mode", summary.semantic_refresh_mode.as_str()),
                field(
                    "provider",
                    summary.semantic_provider.as_deref().unwrap_or("-"),
                ),
                field("model", summary.semantic_model.as_deref().unwrap_or("-")),
                field("records", summary.semantic_records),
            ];
            if let Some(duration_ms) = semantic_duration_ms {
                semantic_fields.push(field("duration_ms", duration_ms));
            }
            output.progress_event(
                OutputLevel::Info,
                "index",
                "semantic",
                &semantic_fields,
                None,
            )?;
        }

        let mut named_files = 0;
        for diagnostic in &summary.diagnostics.entries {
            let path = diagnostic
                .path
                .as_ref()
                .map(|path| path.display().to_string());
            let fields = [
                field("kind", diagnostic.kind.as_str()),
                field("repo", &repository_id),
                field("mode", mode_name),
                field("message", &diagnostic.message),
            ];
            let (level, path) = (OutputLevel::Warn, path.as_deref());
            if diagnostic.kind != ManifestDiagnosticKind::Read || output.is_verbose() {
                output.diagnostic_event(level, "index", "diagnostic", &fields, path)?;
            } else if named_files < MAX_NAMED_FILES {
                named_files += 1;
                output.warning_event(level, "index", "diagnostic", &fields, path)?;
            }
        }
        if named_files == MAX_NAMED_FILES && diagnostics_read > named_files {
            output.warning_event(
                OutputLevel::Warn,
                "index",
                "diagnostic",
                &[
                    field("kind", ManifestDiagnosticKind::Read.as_str()),
                    field("repo", &repository_id),
                    field("mode", mode_name),
                    field("more", diagnostics_read - named_files),
                    field("message", "--verbose names all of them"),
                ],
                None,
            )?;
        }

        // A server can answer from this index now. The generators below can take much longer.
        output.result_event(
            OutputLevel::Ok,
            "index",
            "lexical",
            &[
                field("status", "ready"),
                field("repo", &repository_id),
                field("duration_ms", summary.duration_ms),
            ],
            Some(&root.display().to_string()),
        )?;

        let precise_counters = run_cli_precise_generation(
            &precise_server,
            *output,
            "index",
            &repository_id,
            root,
            begun,
        );
        total_precise.add(precise_counters);
        let duration_ms = started_at.elapsed().as_millis();
        total_duration_ms += duration_ms;

        let mut repo_fields = vec![
            field("status", "ok"),
            field("repo", &repository_id),
            field("mode", mode_name),
            field("snapshot", &summary.snapshot_id),
            field("scanned", summary.files_scanned),
            field("changed", summary.files_changed),
            field("deleted", summary.files_deleted),
            field("diagnostics", diagnostics_total),
            field("diagnostics_walk", diagnostics_walk),
            field("diagnostics_read", diagnostics_read),
            field("diagnostics_parse", diagnostics_parse),
            field("duration_ms", duration_ms),
            field("without_precise_ms", summary.duration_ms),
            field("db", db_path.display()),
        ];
        repo_fields.extend(precise_counter_fields(precise_counters));
        output.progress_event(
            OutputLevel::Ok,
            "index",
            "repo",
            &repo_fields,
            Some(&root.display().to_string()),
        )?;
    }

    let mut summary_fields = vec![
        field("status", "ok"),
        field("mode", mode_name),
        field("repos", repositories.len()),
        field("scanned", total_files_scanned),
        field("changed", total_files_changed),
        field("deleted", total_files_deleted),
        field("diagnostics", total_diagnostics),
        field("diagnostics_walk", total_walk_diagnostics),
        field("diagnostics_read", total_read_diagnostics),
        field("diagnostics_parse", total_parse_diagnostics),
        field("duration_ms", total_duration_ms),
        field("without_precise_ms", total_without_precise_ms),
    ];
    summary_fields.extend(precise_counter_fields(total_precise));
    output.summary_event(OutputLevel::Ok, "index", "complete", &summary_fields, None)?;
    Ok(())
}
