//! Text search over the candidate files, on all threads.
//!
//! Every file is read once and searched as a whole. Lines are only looked at where something
//! matches.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, atomic::Ordering};

use memchr::{memchr, memchr_iter, memrchr};
use rayon::prelude::*;

use crate::domain::{FriggError, FriggResult};

use super::{
    FileMatchSummary, SearchCandidateUniverse, SearchDiagnostic, SearchDiagnosticKind,
    SearchExecutionOutput, SearchLexicalBackend, SearchTextQuery,
    content_scrub::{scrub_search_content, should_scrub_leading_markdown_comment},
    regex_support::LinePattern,
    sort_search_diagnostics_deterministically,
    types::FileMatch,
};

/// Files that one thread searches with the same read buffer, at least.
const FILES_PER_BUFFER: usize = 16;

pub(super) fn search_candidates(
    query: &SearchTextQuery,
    candidate_universe: &SearchCandidateUniverse,
    pattern: &LinePattern,
) -> FriggResult<SearchExecutionOutput> {
    if query.limit == 0 {
        return Ok(SearchExecutionOutput::default());
    }

    let files = candidate_universe
        .repositories
        .iter()
        .flat_map(|repository| {
            let candidates = repository.candidates.iter();
            candidates.map(|candidate| (&repository.repository_id, candidate))
        })
        .collect::<Vec<_>>();
    let cancellation = crate::mcp::search_work_cancellation_token();
    let is_cancelled = || {
        cancellation
            .as_ref()
            .is_some_and(|cancelled| cancelled.load(Ordering::Relaxed))
    };
    let searched = files
        .par_iter()
        .with_min_len(FILES_PER_BUFFER)
        .map_init(Vec::new, |buffer, (repository_id, candidate)| {
            let path = &candidate.relative_path;
            let in_scope = query
                .path_regex
                .as_ref()
                .is_none_or(|scope| scope.is_match(path));
            if !in_scope || is_cancelled() {
                return None;
            }
            let found = read_file(&candidate.absolute_path, buffer)
                .map(|()| search_file(pattern, path, buffer, query.limit));
            match found {
                Ok(found) if found.count == 0 => None,
                found => Some(((*repository_id).clone(), path.clone(), found)),
            }
        })
        .flatten_iter()
        .collect::<Vec<_>>();
    if is_cancelled() {
        return Err(FriggError::Internal("search work cancelled".to_owned()));
    }

    let mut total_matches = 0usize;
    let mut file_matches = BTreeMap::<_, FileMatchSummary>::new();
    let mut diagnostics = candidate_universe.diagnostics.clone();
    for (repository_id, path, found) in searched {
        match found {
            Ok(found) => {
                total_matches = total_matches.saturating_add(found.count);
                file_matches.insert((repository_id, path), found);
            }
            Err(error) => diagnostics.entries.push(SearchDiagnostic {
                repository_id,
                path: Some(path),
                kind: SearchDiagnosticKind::Read,
                message: error.to_string(),
            }),
        }
    }
    sort_search_diagnostics_deterministically(&mut diagnostics.entries);
    // The map and the matches of each file are in the order of the answer.
    let matches = file_matches
        .iter()
        .flat_map(|(file, found)| found.retained.iter().map(|found| found.to_text_match(file)))
        .take(query.limit)
        .collect();

    Ok(SearchExecutionOutput {
        total_matches,
        matches,
        file_matches,
        diagnostics,
        lexical_backend: Some(SearchLexicalBackend::Native),
        lexical_backend_note: None,
    })
}

fn read_file(path: &Path, buffer: &mut Vec<u8>) -> io::Result<()> {
    buffer.clear();
    // `take` hides the file from the standard library, which would ask for its size first.
    File::open(path)?.take(u64::MAX).read_to_end(buffer)?;
    Ok(())
}

/// Counts all matches of a file and keeps the first `limit`.
fn search_file(
    pattern: &LinePattern,
    path: &str,
    content: &[u8],
    limit: usize,
) -> FileMatchSummary {
    let mut found = FileMatchSummary::default();
    let content = content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content);
    // Most files have no match, and many of them are images or other data that is slow to decode.
    // Scrubbing adds spaces to Markdown files, so those are decoded first.
    let is_scrubbed = should_scrub_leading_markdown_comment(path);
    if content.is_empty() || !is_scrubbed && pattern.is_missing_in(content) {
        return found;
    }
    // Text that is not UTF-8 is searched and shown with replacement characters. Checking first is
    // faster than leaving it all to `from_utf8_lossy`.
    let text = std::str::from_utf8(content)
        .map_or_else(|_| String::from_utf8_lossy(content), Cow::Borrowed);
    let text = pattern.prepare(scrub_search_content(path, &text));
    let text = text.strip_suffix('\n').unwrap_or(&text);

    let bytes = text.as_bytes();
    let mut line = 1;
    let mut line_start = 0;
    let mut line_end = None;
    let mut excerpt = Arc::default();
    pattern.for_each_start(text, |start| {
        found.count += 1;
        if found.retained.len() >= limit {
            return;
        }
        if line_end.is_none_or(|end| start > end) {
            line += memchr_iter(b'\n', &bytes[line_start..start]).count();
            line_start = memrchr(b'\n', &bytes[..start]).map_or(0, |end| end + 1);
            let end = memchr(b'\n', &bytes[start..]).map_or(bytes.len(), |end| start + end);
            line_end = Some(end);
            excerpt = Arc::from(text[line_start..end].trim_end_matches('\r'));
        }
        found.retained.push(FileMatch {
            line,
            column: start - line_start + 1,
            excerpt: Arc::clone(&excerpt),
        });
    });
    found
}
