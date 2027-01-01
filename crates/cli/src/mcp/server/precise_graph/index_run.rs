//! Two-phase SCIP generation for `frigg index`, separate from the server's watcher.
//!
//! Built-in generators and tool discovery can overlap database indexing. External tools
//! must wait until indexing finishes reading the SCIP files they replace.

use std::thread::JoinHandle;

use super::*;
use crate::indexer::IndexPlan;
use crate::manifest_validation::{LiveFiles, with_file_checks_of_request, with_listed_files};

/// CLI generation plan and worker handles. Pass to `FriggMcpServer::finish_precise_generation`
/// after database indexing to collect results and run any deferred tools.
/// Dropping the plan detaches running workers and skips deferred work.
pub struct PreciseGenerationRun {
    pub changed: usize,
    pub deleted: usize,
    workspace: AttachedWorkspace,
    generators: Vec<(PreciseGeneratorSpec, Option<JoinHandle<BegunGeneration>>)>,
    threads: usize,
}

/// Work that the second phase can reuse.
pub(super) enum BegunGeneration {
    /// The built-in generator already ran.
    Finished(WorkspacePreciseGenerationSummary),
    /// Tool discovery finished, possibly with an error. No generator ran.
    LookedUp(PreciseToolLookup),
}

impl FriggMcpServer {
    /// Start generation from the index plan's file snapshot when available. Later edits
    /// must remain visible to the next run. An unknown repository id is an error.
    #[doc(hidden)]
    pub fn begin_precise_generation(
        &self,
        repository_id: &str,
        changed_paths: &[String],
        deleted_paths: &[String],
        plan: Option<&IndexPlan>,
        threads: usize,
    ) -> Result<PreciseGenerationRun, String> {
        let workspace = self.workspace_for_precise_generation(repository_id)?;
        let listed = plan.and_then(|plan| LiveFiles::of_index(plan, &workspace.root));
        // Serialize built-in generators because each uses the full thread budget.
        let turn = Arc::new(Mutex::new(()));
        let generators = with_listed_files(&workspace.root, listed, || {
            let files = RepositoryFiles::new(&workspace.root);
            let is_needed = |spec: &PreciseGeneratorSpec,
                             changed: &[String],
                             deleted: &[String]| {
                self.workspace_precise_generation_needed(&workspace, spec, changed, deleted, &files)
            };
            let mut specs = Self::precise_generator_specs();
            // Check even with an empty delta: a previous run may have updated the database
            // but stopped before writing the built-in index.
            let is_behind = |spec: &PreciseGeneratorSpec| {
                let own = OwnIndex::of(&workspace.root, spec);
                own.is_some_and(|own| match own.is_complete() {
                    true => {
                        !own.is_current(&files) && own.has_sources(&files) && !own.is_unwanted()
                    }
                    false => is_needed(spec, &[], &[]),
                })
            };
            specs.retain(|spec| is_needed(spec, changed_paths, deleted_paths) || is_behind(spec));
            let begin = |spec: PreciseGeneratorSpec| {
                let (root, turn) = (workspace.root.clone(), Arc::clone(&turn));
                let begun = with_file_checks_of_request(move || {
                    let found = Self::probe_precise_generator_tool(&root, &spec);
                    let is_own = matches!(&found, Ok((tool, _)) if tool.command == OWN_TOOL);
                    let own = OwnIndex::of(&root, &spec).filter(|_| is_own);
                    let Some(own) = own else {
                        return BegunGeneration::LookedUp(found);
                    };
                    let _turn = symbol_index::lock(&turn);
                    let started_at = Instant::now();
                    let mut summary = own.run(Self::scip_now_unix_ms(), threads);
                    summary.duration_ms = Some(started_at.elapsed().as_millis() as u64);
                    BegunGeneration::Finished(summary)
                });
                // A single-threaded run defers probing and generation, not selection.
                let run = (threads > 1).then(|| std::thread::spawn(begun));
                (spec, run)
            };
            specs.into_iter().map(begin).collect()
        });
        Ok(PreciseGenerationRun {
            changed: changed_paths.len(),
            deleted: deleted_paths.len(),
            workspace,
            generators,
            threads,
        })
    }

    /// Finish generation and refresh projections without loading a graph the CLI would discard.
    #[doc(hidden)]
    pub fn finish_precise_generation(
        &self,
        run: PreciseGenerationRun,
    ) -> WorkspacePreciseGenerationRunSummary {
        let action = run.plan().action;
        let PreciseGenerationRun {
            workspace,
            generators: begun,
            threads,
            ..
        } = run;
        let mut generators = Vec::new();
        for (spec, begun) in begun {
            // Retry a panicked worker as if it never started.
            let begun = begun.and_then(|begun| begun.join().ok());
            let summary =
                self.run_workspace_precise_generation(&workspace, &spec, threads, begun, None);
            self.scip_cache_workspace_precise_generation(
                &workspace.repository_id,
                spec.generator_id,
                summary.clone(),
            );
            let plan_item = Self::precise_generation_plan_item(&workspace, &spec);
            generators.push(WorkspacePreciseGenerationRunItem {
                generator_id: plan_item.generator_id,
                language: plan_item.language,
                tool: plan_item.tool,
                expected_output_path: plan_item.expected_output_path,
                summary,
            });
        }

        let is_success = |item: &WorkspacePreciseGenerationRunItem| {
            item.summary.status == WorkspacePreciseGenerationStatus::Succeeded
        };
        if generators.iter().any(is_success) {
            self.refresh_projections_for_generated_scip(&workspace);
            self.invalidate_repository_navigation_caches(&workspace.repository_id);
            self.forget_whether_own_indexes_are_current(&workspace.repository_id);
        }
        WorkspacePreciseGenerationRunSummary { action, generators }
    }
}

impl PreciseGenerationRun {
    /// Report the selected generators without waiting for workers.
    pub fn plan(&self) -> WorkspacePreciseGenerationPlanSummary {
        let generators = self.generators.iter();
        let generators = generators
            .map(|(spec, _)| FriggMcpServer::precise_generation_plan_item(&self.workspace, spec))
            .collect::<Vec<_>>();
        let action = match generators.is_empty() {
            true => WorkspacePreciseGenerationAction::SkippedNoWork,
            false => WorkspacePreciseGenerationAction::Triggered,
        };
        WorkspacePreciseGenerationPlanSummary { action, generators }
    }
}
