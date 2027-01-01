//! Optional ripgrep accelerator for lexical search. Bounded `rg --json` batches use the
//! searcher's candidate paths; scrubbed Markdown requires the native scanner.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock, RwLock};

use serde_json::Value;

use crate::domain::{FriggError, FriggResult, model::TextMatch};
use crate::settings::{LexicalBackendMode, LexicalRuntimeConfig};

use super::{
    FileMatchSummary, SearchCandidateUniverse, SearchDiagnostic, SearchDiagnosticKind,
    SearchExecutionDiagnostics, SearchExecutionOutput, SearchLexicalBackend, SearchTextQuery,
    ordering::{BoundedTextMatches, text_match_candidate_order},
    sort_matches_deterministically, sort_search_diagnostics_deterministically,
    types::FileMatch,
};

const RIPGREP_BATCH_ARG_BYTES_LIMIT: usize = 96 * 1024;
const RIPGREP_BATCH_FILE_LIMIT: usize = 512;

static RIPGREP_AVAILABILITY_CACHE: OnceLock<RwLock<BTreeMap<String, RipgrepAvailability>>> =
    OnceLock::new();

#[derive(Debug, Clone)]
pub(super) struct RipgrepExecutable {
    program: OsString,
    display: String,
    version: String,
}

#[derive(Debug, Clone)]
enum RipgrepAvailability {
    Available(RipgrepExecutable),
    Unavailable(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RipgrepPatternMode {
    Literal,
    Regex,
}

impl RipgrepPatternMode {
    fn as_note(self) -> &'static str {
        match self {
            Self::Literal => "literal",
            Self::Regex => "regex",
        }
    }
}

pub(super) fn resolve_ripgrep_executable(
    lexical_runtime: &LexicalRuntimeConfig,
) -> Result<Option<RipgrepExecutable>, String> {
    if lexical_runtime.backend == LexicalBackendMode::Native {
        return Ok(None);
    }

    let program = lexical_runtime
        .ripgrep_executable
        .clone()
        .map(OsString::from)
        .unwrap_or_else(|| OsString::from("rg"));
    let key = lexical_runtime
        .ripgrep_executable
        .as_ref()
        .map(|path| format!("path:{}", path.display()))
        .unwrap_or_else(|| "path:rg".to_owned());
    let cache = RIPGREP_AVAILABILITY_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()));

    if let Some(cached) = cache
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()
    {
        return match cached {
            RipgrepAvailability::Available(executable) => Ok(Some(executable)),
            RipgrepAvailability::Unavailable(reason) => Err(reason),
        };
    }

    let output = Command::new(&program)
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let reason = if reason.is_empty() {
            format!(
                "ripgrep version probe failed for {}",
                program.to_string_lossy()
            )
        } else {
            reason
        };
        cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, RipgrepAvailability::Unavailable(reason.clone()));
        return Err(reason);
    }

    let version = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("ripgrep")
        .trim()
        .to_owned();
    let executable = RipgrepExecutable {
        display: program.to_string_lossy().into_owned(),
        program,
        version,
    };
    cache
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, RipgrepAvailability::Available(executable.clone()));
    Ok(Some(executable))
}

#[cfg(test)]
pub(crate) fn clear_ripgrep_availability_cache() {
    if let Some(cache) = RIPGREP_AVAILABILITY_CACHE.get() {
        cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

/// Count occurrences across all batches and keep a bounded prefix per file and
/// globally. A failed batch discards the partial result so the caller can retry
/// the entire search with the native scanner.
pub(super) fn search_with_ripgrep_in_universe(
    executable: &RipgrepExecutable,
    query: &SearchTextQuery,
    candidate_universe: &SearchCandidateUniverse,
    mode: RipgrepPatternMode,
) -> FriggResult<SearchExecutionOutput> {
    let mut matches = Vec::new();
    let mut diagnostics = candidate_universe.diagnostics.clone();
    let mut total_matches = 0usize;
    let mut file_matches = BTreeMap::new();

    for repository in &candidate_universe.repositories {
        if crate::mcp::search_work_should_stop() {
            return Err(FriggError::Internal("search work cancelled".to_owned()));
        }
        let filtered_paths = repository
            .candidates
            .iter()
            .filter(|candidate| {
                query
                    .path_regex
                    .as_ref()
                    .is_none_or(|path_regex| path_regex.is_match(&candidate.relative_path))
            })
            .map(|candidate| candidate.relative_path.clone())
            .collect::<Vec<_>>();
        if filtered_paths.is_empty() {
            continue;
        }

        for batch in batch_candidate_paths(&filtered_paths)? {
            let mut output = run_ripgrep_batch(
                executable,
                &repository.root,
                &query.query,
                batch,
                mode,
                query.limit,
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "ripgrep {} execution failed for {}: {err}",
                    mode.as_note(),
                    repository.root.display()
                ))
            })?;
            for matched in &mut output.matches {
                matched.repository_id = repository.repository_id.clone();
            }
            for ((_, path), summary) in output.file_matches {
                let merged = file_matches
                    .entry((repository.repository_id.clone(), path))
                    .or_insert_with(FileMatchSummary::default);
                merged.count = merged.count.saturating_add(summary.count);
                merged.retained.extend(summary.retained);
                merged.retained.truncate(query.limit);
            }
            total_matches = total_matches.saturating_add(output.total_matches);
            matches.extend(output.matches);
            diagnostics.entries.extend(output.diagnostics.entries);
        }
    }

    sort_matches_deterministically(&mut matches);
    matches.truncate(query.limit);
    sort_search_diagnostics_deterministically(&mut diagnostics.entries);
    diagnostics.entries.dedup();

    Ok(SearchExecutionOutput {
        total_matches,
        matches,
        file_matches,
        diagnostics,
        lexical_backend: Some(SearchLexicalBackend::Ripgrep),
        lexical_backend_note: Some(format!(
            "ripgrep accelerator active ({}) via {}",
            executable.version, executable.display
        )),
    })
}

fn batch_candidate_paths(paths: &[String]) -> FriggResult<Vec<Vec<String>>> {
    let mut batches = Vec::new();
    let mut current = Vec::new();
    let mut current_bytes = 0usize;

    for path in paths {
        if path.len().saturating_add(1) > RIPGREP_BATCH_ARG_BYTES_LIMIT {
            return Err(FriggError::Internal(format!(
                "candidate path exceeds ripgrep argv byte budget: {} bytes > {} bytes",
                path.len().saturating_add(1),
                RIPGREP_BATCH_ARG_BYTES_LIMIT
            )));
        }
        let next_bytes = current_bytes.saturating_add(path.len()).saturating_add(1);
        if !current.is_empty()
            && (current.len() >= RIPGREP_BATCH_FILE_LIMIT
                || next_bytes > RIPGREP_BATCH_ARG_BYTES_LIMIT)
        {
            batches.push(current);
            current = Vec::new();
            current_bytes = 0;
        }
        current_bytes = current_bytes.saturating_add(path.len()).saturating_add(1);
        current.push(path.clone());
    }

    if !current.is_empty() {
        batches.push(current);
    }

    Ok(batches)
}

fn run_ripgrep_batch(
    executable: &RipgrepExecutable,
    root: &PathBuf,
    query: &str,
    candidate_paths: Vec<String>,
    mode: RipgrepPatternMode,
    limit: usize,
) -> Result<SearchExecutionOutput, String> {
    let allowed_paths = candidate_paths.iter().cloned().collect::<BTreeSet<_>>();
    let mut command = Command::new(&executable.program);
    command
        .current_dir(root)
        .arg("--json")
        .arg("--color")
        .arg("never")
        .arg("--line-number");
    if mode == RipgrepPatternMode::Literal {
        command.arg("--fixed-strings");
    }
    command.arg("-e").arg(query).arg("--");
    for path in &candidate_paths {
        command.arg(path);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = command.spawn().map_err(|err| err.to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ripgrep did not expose stdout".to_owned())?;
    let reader = BufReader::new(stdout);
    let use_bounded_retention = limit != usize::MAX;
    let mut matches = BoundedTextMatches::with_limit(limit, use_bounded_retention);
    let mut total_matches = 0usize;
    let mut file_matches = BTreeMap::new();
    let mut diagnostics = SearchExecutionDiagnostics::default();

    for line in reader.lines() {
        if crate::mcp::search_work_should_stop() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("search work cancelled".to_owned());
        }
        let line = line.map_err(|err| err.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let Some(matched_line) = parse_ripgrep_event_line(&line)? else {
            continue;
        };
        if matched_line.spans.is_empty() || !allowed_paths.contains(&matched_line.path) {
            continue;
        }
        total_matches = total_matches.saturating_add(matched_line.spans.len());
        let summary = file_matches
            .entry((String::new(), matched_line.path.clone()))
            .or_insert_with(FileMatchSummary::default);
        summary.count = summary.count.saturating_add(matched_line.spans.len());
        for (column, matched_bytes) in matched_line.spans {
            // A hit outside the global prefix may still be needed after per-file capping.
            let retain_for_file = summary.retained.len() < limit;
            let is_non_improving = matches.is_full()
                && matches.worst().is_some_and(|worst| {
                    !text_match_candidate_order(
                        "",
                        &matched_line.path,
                        matched_line.line,
                        column,
                        &matched_line.excerpt,
                        worst,
                    )
                    .is_lt()
                });
            if retain_for_file {
                summary.retained.push(FileMatch {
                    line: matched_line.line,
                    column,
                    matched_bytes,
                    excerpt: Arc::clone(&matched_line.excerpt),
                });
            }
            if is_non_improving {
                continue;
            }
            matches.push(TextMatch {
                match_id: None,
                target_ref: None,
                repository_id: String::new(),
                path: matched_line.path.clone(),
                line: matched_line.line,
                column,
                matched_bytes,
                excerpt: Arc::clone(&matched_line.excerpt),
                witness_score_hint_millis: None,
            });
        }
    }

    let output = child.wait_with_output().map_err(|err| err.to_string())?;
    match output.status.code() {
        Some(0 | 1) => {}
        Some(code) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            let message = if stderr.is_empty() {
                format!("ripgrep exited with status {code}")
            } else {
                stderr
            };
            diagnostics.entries.push(SearchDiagnostic {
                repository_id: String::new(),
                path: None,
                kind: SearchDiagnosticKind::Read,
                message: message.clone(),
            });
            return Err(message);
        }
        None => return Err("ripgrep terminated by signal".to_owned()),
    }

    let matches = matches.into_final_matches(limit);

    Ok(SearchExecutionOutput {
        total_matches,
        matches,
        file_matches,
        diagnostics,
        lexical_backend: Some(SearchLexicalBackend::Ripgrep),
        lexical_backend_note: Some(format!(
            "ripgrep accelerator active ({}) via {}",
            executable.version, executable.display
        )),
    })
}

/// One matched line with the one-based column and byte length of each hit.
struct RipgrepMatchedLine {
    path: String,
    line: usize,
    excerpt: Arc<str>,
    spans: Vec<(usize, usize)>,
}

fn parse_ripgrep_event_line(line: &str) -> Result<Option<RipgrepMatchedLine>, String> {
    let value: Value = serde_json::from_str(line).map_err(|err| err.to_string())?;
    if value.get("type").and_then(Value::as_str) != Some("match") {
        return Ok(None);
    }

    let data = value
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| "ripgrep match event missing data".to_owned())?;
    let path = data
        .get("path")
        .and_then(extract_ripgrep_text)
        .ok_or_else(|| "ripgrep match event missing path".to_owned())?;
    let line_number =
        data.get("line_number")
            .and_then(Value::as_u64)
            .ok_or_else(|| "ripgrep match event missing line_number".to_owned())? as usize;
    let excerpt = data
        .get("lines")
        .and_then(extract_ripgrep_text)
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n'])
        .into();
    let submatches = data
        .get("submatches")
        .and_then(Value::as_array)
        .ok_or_else(|| "ripgrep match event missing submatches".to_owned())?;

    let spans = submatches
        .iter()
        .map(|submatch| -> Result<_, String> {
            let offset = |key| {
                submatch
                    .get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| format!("ripgrep submatch missing {key}"))
            };
            let start = offset("start")?;
            let len = offset("end")?
                .checked_sub(start)
                .ok_or("reversed ripgrep submatch")?;
            Ok((start.saturating_add(1), len))
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Some(RipgrepMatchedLine {
        path: normalize_ripgrep_path(&path),
        line: line_number,
        excerpt,
        spans,
    }))
}

fn extract_ripgrep_text(value: &Value) -> Option<String> {
    value
        .get("text")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .or_else(|| {
            value
                .get("bytes")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
}

fn normalize_ripgrep_path(raw: &str) -> String {
    raw.strip_prefix("./").unwrap_or(raw).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ripgrep_batching_rejects_single_path_over_argv_budget() {
        let oversized = "a".repeat(RIPGREP_BATCH_ARG_BYTES_LIMIT);
        let error = batch_candidate_paths(&[oversized]).expect_err("oversized path should fail");
        assert!(
            error
                .to_string()
                .contains("candidate path exceeds ripgrep argv byte budget"),
            "unexpected error: {error}"
        );
    }
}
