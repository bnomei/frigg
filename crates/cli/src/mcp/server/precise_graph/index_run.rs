//! The SCIP work that belongs to an index run of the command line.
//!
//! Most of it needs nothing from the database. So it begins as soon as the index knows the files of
//! the repository, and goes on beside the other stages: Frigg's own indexes are written, and the
//! external tools are looked up. Only the tools themselves run after the index, because the index
//! reads the SCIP files that they write.
//!
//! A server does not come here. Its watcher starts Frigg's own generators after an edit.

use std::thread::JoinHandle;

use super::*;
use crate::indexer::IndexPlan;
use crate::manifest_validation::{LiveFiles, with_file_checks_of_request, with_listed_files};

/// The generators that an index run needs, with what they have begun.
pub struct PreciseGenerationRun {
    /// Number of changed files.
    pub changed: usize,
    /// Number of deleted files.
    pub deleted: usize,
    workspace: AttachedWorkspace,
    generators: Vec<(PreciseGeneratorSpec, Option<JoinHandle<BegunGeneration>>)>,
    threads: usize,
}

/// How far a generator came beside the index.
pub(super) enum BegunGeneration {
    /// Frigg made the index itself.
    Finished(WorkspacePreciseGenerationSummary),
    /// The external tool that has to run now, if there is one.
    LookedUp(PreciseToolLookup),
}

impl FriggMcpServer {
    /// Decides which SCIP generators have work after these changes, and begins with it.
    ///
    /// With the plan of an index run nothing lists the files of the repository again. What was
    /// edited since then has another size or date than in that list, so the next run notices it.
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
        // One after the other, because each of Frigg's own generators uses all threads.
        let turn = Arc::new(Mutex::new(()));
        let generators = with_listed_files(&workspace.root, listed, || {
            let files = RepositoryFiles::new(&workspace.root);
            let is_needed = |spec: &PreciseGeneratorSpec,
                             changed: &[String],
                             deleted: &[String]| {
                self.workspace_precise_generation_needed(&workspace, spec, changed, deleted, &files)
            };
            let mut specs = Self::precise_generator_specs();
            // Whatever changed, an index of Frigg's own can be missing or outdated: the run that saw the
            // last change may have stopped after the database, before it wrote this index.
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
                // One thread would only be shared.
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

    /// Runs the rest of the generators, and reports all of them.
    ///
    /// The graph is not loaded here, because a command ends right after this and would discard it.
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
            // What panicked is done again, like what did not begin.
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
    /// Which generators run.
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
