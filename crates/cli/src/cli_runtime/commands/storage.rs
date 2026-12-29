//! CLI storage commands for init and prune.
//!
//! `init` may also run synchronous precise-artifact generation when configured SCIP generators
//! are needed but their workspace artifacts are still missing.

use std::error::Error;
use std::io;
use std::path::Path;

use frigg::settings::FriggConfig;
use frigg::storage::Storage;

use frigg::mcp::FriggMcpServer;

use super::{CliPreciseGenerationCounters, precise_counter_fields, run_cli_precise_generation};
use crate::cli_runtime::storage_paths::{
    ensure_storage_db_path_for_write, resolve_storage_db_path,
};
use crate::cli_runtime::{CliOutput, OutputLevel, field, format_output_event_line, reported_error};

fn storage_failure_next_step(command_name: &str, error: &str, db_path: &Path) -> String {
    if error.contains("move the remaining SQLite files aside") {
        return "stop all processes using the index before moving any SQLite files".to_owned();
    }

    if error.contains("storage db file is missing") {
        return format!(
            "run `frigg init` or `frigg index` to create current storage at {}",
            db_path.display()
        );
    }

    if error.contains("exists but is not a file") {
        return format!(
            "move or delete {}, then run `frigg init` or `frigg index`",
            db_path.display()
        );
    }

    if error.contains("storage schema is uninitialized") {
        return format!(
            "run `frigg init` or `frigg index`; if {} is not a Frigg database, delete it first",
            db_path.display()
        );
    }

    if error.contains("storage schema is incompatible") {
        return format!(
            "run `frigg index` to rebuild an older index; if a newer Frigg or another program wrote {}, delete it first",
            db_path.display()
        );
    }

    if error.contains("schema version mismatch") || error.contains("missing required table") {
        return format!(
            "delete {} and run `frigg index` to rebuild Frigg's local index state",
            db_path.display()
        );
    }

    if error.contains("semantic_chunks_have_valid_embeddings") {
        return format!(
            "delete {} and run `frigg index` to embed every chunk again",
            db_path.display()
        );
    }

    if error.contains("readonly")
        || error.contains("read-only")
        || error.contains("permission")
        || error.contains("Permission")
    {
        return format!(
            "check write permissions for {} and its parent directory, then rerun `{command_name}`",
            db_path.display()
        );
    }

    format!(
        "rerun `frigg --verbose {command_name}`; if the error persists, delete {db_path} and run `frigg index`",
        db_path = db_path.display()
    )
}

/// Emits a structured storage failure line with an operator-facing next-step hint.
pub(crate) fn report_storage_failure(
    output: &CliOutput,
    command_name: &str,
    repositories_len: usize,
    repository_id: &str,
    root: &Path,
    db_path: &Path,
    err: &dyn Error,
) -> io::Result<()> {
    let error = err.to_string();
    output.error_event(
        command_name,
        "failed",
        &[
            field("status", "failed"),
            field("repos", repositories_len),
            field("repo", repository_id),
            field("db", db_path.display()),
            field(
                "next",
                storage_failure_next_step(command_name, &error, db_path),
            ),
            field("error", error),
        ],
        Some(&root.display().to_string()),
    )
}

#[cfg(test)]
pub(crate) fn run_storage_init_command(config: &FriggConfig) -> Result<(), Box<dyn Error>> {
    run_storage_init_command_with_output(config, &CliOutput::normal())
}

/// Bootstraps storage tables for every workspace root and may run synchronous precise generation.
pub(crate) fn run_storage_init_command_with_output(
    config: &FriggConfig,
    output: &CliOutput,
) -> Result<(), Box<dyn Error>> {
    let repositories = config.repositories();
    let command_name = "init";
    let precise_server = FriggMcpServer::new(config.clone());
    let mut total_precise = CliPreciseGenerationCounters::default();

    output.progress_event(
        OutputLevel::Info,
        command_name,
        "start",
        &[
            field("status", "starting"),
            field("repos", repositories.len()),
        ],
        None,
    )?;

    for repo in &repositories {
        let root = match config.root_by_repository_id(&repo.repository_id.0) {
            Some(root) => root,
            None => {
                let message = format_output_event_line(
                    OutputLevel::Error,
                    command_name,
                    "failed",
                    &[
                        field("status", "failed"),
                        field("repo", &repo.repository_id.0),
                        field("error", "workspace root lookup failed"),
                    ],
                    None,
                );
                output.error_event(
                    command_name,
                    "failed",
                    &[
                        field("status", "failed"),
                        field("repo", &repo.repository_id.0),
                        field("error", "workspace root lookup failed"),
                    ],
                    None,
                )?;
                return Err(reported_error(message));
            }
        };
        let db_path = ensure_storage_db_path_for_write(root, command_name)?;
        let storage = Storage::new(&db_path);

        if let Err(err) = storage.initialize() {
            report_storage_failure(
                output,
                command_name,
                repositories.len(),
                &repo.repository_id.0,
                root,
                &db_path,
                &err,
            )?;
            return Err(reported_error(format!(
                "{command_name} failed for repository_id={} root={} db={}: {err}",
                repo.repository_id.0,
                root.display(),
                db_path.display()
            )));
        }

        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let begun =
            precise_server.begin_precise_generation(&repo.repository_id.0, &[], &[], None, threads);
        let precise_counters = run_cli_precise_generation(
            &precise_server,
            *output,
            command_name,
            &repo.repository_id.0,
            root,
            begun,
        );
        total_precise.add(precise_counters);

        let mut repo_fields = vec![
            field("status", "ok"),
            field("repo", &repo.repository_id.0),
            field("db", db_path.display()),
        ];
        repo_fields.extend(precise_counter_fields(precise_counters));
        output.progress_event(
            OutputLevel::Ok,
            command_name,
            "repo",
            &repo_fields,
            Some(&root.display().to_string()),
        )?;
    }

    let mut summary_fields = vec![field("status", "ok"), field("repos", repositories.len())];
    summary_fields.extend(precise_counter_fields(total_precise));
    output.summary_event(
        OutputLevel::Ok,
        command_name,
        "complete",
        &summary_fields,
        None,
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn run_prune_storage_command(
    config: &FriggConfig,
    keep_manifest_snapshots: usize,
) -> Result<(), Box<dyn Error>> {
    run_prune_storage_command_with_output(config, keep_manifest_snapshots, &CliOutput::normal())
}

/// Prunes retained manifest snapshots across configured workspace roots.
pub(crate) fn run_prune_storage_command_with_output(
    config: &FriggConfig,
    keep_manifest_snapshots: usize,
    output: &CliOutput,
) -> Result<(), Box<dyn Error>> {
    let repositories = config.repositories();
    let command_name = "prune-storage";
    let mut total_manifest_snapshots_deleted = 0usize;
    output.progress_event(
        OutputLevel::Info,
        command_name,
        "start",
        &[
            field("status", "starting"),
            field("repos", repositories.len()),
            field("keep_manifest_snapshots", keep_manifest_snapshots),
        ],
        None,
    )?;

    for repo in &repositories {
        let root = match config.root_by_repository_id(&repo.repository_id.0) {
            Some(root) => root,
            None => {
                let message = format_output_event_line(
                    OutputLevel::Error,
                    command_name,
                    "failed",
                    &[
                        field("status", "failed"),
                        field("repo", &repo.repository_id.0),
                        field("error", "workspace root lookup failed"),
                    ],
                    None,
                );
                output.error_event(
                    command_name,
                    "failed",
                    &[
                        field("status", "failed"),
                        field("repo", &repo.repository_id.0),
                        field("error", "workspace root lookup failed"),
                    ],
                    None,
                )?;
                return Err(reported_error(message));
            }
        };
        let db_path = resolve_storage_db_path(root, command_name)?;
        let storage = Storage::new(&db_path);
        if let Err(err) = storage.require_current_schema() {
            report_storage_failure(
                output,
                command_name,
                repositories.len(),
                &repo.repository_id.0,
                root,
                &db_path,
                &err,
            )?;
            return Err(reported_error(format!(
                "{command_name} failed for repository_id={} root={} db={}: {err}",
                repo.repository_id.0,
                root.display(),
                db_path.display()
            )));
        }

        let deleted_manifest_snapshots = match storage
            .prune_repository_snapshots(&repo.repository_id.0, keep_manifest_snapshots)
        {
            Ok(deleted) => deleted,
            Err(err) => {
                report_storage_failure(
                    output,
                    command_name,
                    repositories.len(),
                    &repo.repository_id.0,
                    root,
                    &db_path,
                    &err,
                )?;
                return Err(reported_error(format!(
                    "{command_name} failed for repository_id={} root={} db={}: {err}",
                    repo.repository_id.0,
                    root.display(),
                    db_path.display()
                )));
            }
        };

        if let Err(err) = storage.verify_runtime_readiness() {
            report_storage_failure(
                output,
                command_name,
                repositories.len(),
                &repo.repository_id.0,
                root,
                &db_path,
                &err,
            )?;
            return Err(reported_error(format!(
                "{command_name} failed for repository_id={} root={} db={}: {err}",
                repo.repository_id.0,
                root.display(),
                db_path.display()
            )));
        }

        total_manifest_snapshots_deleted += deleted_manifest_snapshots;
        output.progress_event(
            OutputLevel::Ok,
            command_name,
            "repo",
            &[
                field("status", "ok"),
                field("repo", &repo.repository_id.0),
                field("keep_manifest_snapshots", keep_manifest_snapshots),
                field("manifest_snapshots_deleted", deleted_manifest_snapshots),
                field("db", db_path.display()),
            ],
            Some(&root.display().to_string()),
        )?;
    }

    output.summary_event(
        OutputLevel::Ok,
        command_name,
        "complete",
        &[
            field("status", "ok"),
            field("repos", repositories.len()),
            field("keep_manifest_snapshots", keep_manifest_snapshots),
            field(
                "manifest_snapshots_deleted",
                total_manifest_snapshots_deleted,
            ),
        ],
        None,
    )?;

    Ok(())
}
