//! Text search over the candidate files, on all threads.
//!
//! Every file is read once and searched as a whole. Lines are only looked at where something
//! matches.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, atomic::Ordering};
use std::time::SystemTime;

use memchr::{memchr, memchr_iter, memrchr};
use rayon::prelude::*;

use crate::domain::{FriggError, FriggResult};
use crate::workspace_file;

use super::{
    FileMatchSummary, SearchCandidateFile, SearchCandidateUniverse, SearchDiagnostic,
    SearchDiagnosticKind, SearchExecutionOutput, SearchLexicalBackend, SearchTextQuery,
    content_scrub::{scrub_search_content, should_scrub_leading_markdown_comment},
    file_pieces::{FilePiecesStore, Known, KnownBlocks, PieceSet, settled_before},
    regex_support::LinePattern,
    sort_search_diagnostics_deterministically,
    types::FileMatch,
};

/// Files that one thread searches with the same read buffer, at least.
const FILES_PER_BUFFER: usize = 16;
/// Files that a search reads before it looks for the first time whether it has enough matches.
const FIRST_FILES: usize = 128;

/// What a search has to find.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wanted {
    /// Every match, because the answer counts them.
    AllMatches,
    /// The matches up to the limit, for a question that searches the files several times.
    FirstMatches,
}

pub(super) fn search_candidates(
    query: &SearchTextQuery,
    candidate_universe: &SearchCandidateUniverse,
    pattern: &LinePattern,
    wanted: Wanted,
) -> FriggResult<SearchExecutionOutput> {
    if query.limit == 0 {
        return Ok(SearchExecutionOutput::default());
    }

    let files = candidate_universe
        .repositories
        .iter()
        .flat_map(|repository| {
            let candidates = repository.candidates.iter();
            candidates.map(move |candidate| (repository, candidate))
        })
        .collect::<Vec<_>>();
    let cancellation = crate::mcp::search_work_cancellation_token();
    let is_cancelled = || {
        cancellation
            .as_ref()
            .is_some_and(|cancelled| cancelled.load(Ordering::Relaxed))
    };
    let listed_at = candidate_universe.listed_at;
    // The files to read, and what is known about them.
    let mut files = files
        .into_par_iter()
        .with_min_len(FILES_PER_BUFFER)
        .filter_map(|(repository, candidate)| {
            let mut paths = query.path_regex.iter();
            if !paths.all(|scope| scope.is_match(&candidate.relative_path)) || is_cancelled() {
                return None;
            }
            let known = pattern
                .needed()
                .map(|needed| FilePiecesStore::of_process().look_up(candidate, needed, listed_at));
            (known != Some(Known::CannotMatch)).then_some((repository, candidate, known))
        })
        .collect::<Vec<_>>();
    // The files of a repository are next to each other.
    let of_repositories = files.chunk_by(|(one, ..), (other, ..)| std::ptr::eq(*one, *other));
    let outdated = of_repositories.map(|files| {
        let outdated = files
            .iter()
            .filter(|(_, _, known)| *known == Some(Known::Outdated));
        let outdated = outdated.map(|(_, candidate, _)| Arc::clone(candidate));
        (files[0].0.root.clone(), outdated.collect::<Vec<_>>())
    });
    let outdated = outdated.filter(|(_, outdated)| !outdated.is_empty());
    let outdated = outdated.collect::<Vec<_>>();
    let settled = (wanted == Wanted::FirstMatches && !outdated.is_empty())
        .then(|| settled_before(SystemTime::now()));
    let mut searched = Vec::new();
    let mut count = files.len();
    if wanted == Wanted::FirstMatches {
        files.sort_by_key(|(repository, candidate, _)| {
            (&repository.repository_id, &candidate.relative_path)
        });
        count = FIRST_FILES;
    }
    let mut found_count = 0;
    while !files.is_empty() {
        if found_count >= query.limit && wanted == Wanted::FirstMatches {
            // Matches of later files are not needed, but a file that cannot be read is reported.
            files.retain(|(_, _, known)| {
                !matches!(known, Some(Known::MayMatch | Known::MayMatchIn(_)))
            });
            count = files.len();
        }
        let rest = files.split_off(count.min(files.len()));
        let read = files
            .into_par_iter()
            .with_min_len(FILES_PER_BUFFER)
            .map_init(
                || (Vec::new(), None),
                |(buffer, pieces), (repository, candidate, known)| {
                    let root = &repository.root;
                    if is_cancelled() {
                        return None;
                    }
                    let found = match known {
                        Some(Known::MayMatchIn(blocks)) => {
                            search_blocks(pattern, root, candidate, &blocks, query.limit, buffer)
                        }
                        Some(Known::Outdated)
                            if settled.is_some_and(|settled| {
                                let pieces = pieces.get_or_insert_with(PieceSet::new);
                                let store = FilePiecesStore::of_process();
                                store.add_file(root, candidate, listed_at, settled, pieces, buffer)
                            }) =>
                        {
                            Ok(search_file(
                                pattern,
                                &candidate.relative_path,
                                buffer,
                                query.limit,
                            ))
                        }
                        _ => read_and_search(pattern, root, candidate, query.limit, buffer),
                    };
                    match found {
                        Ok(found) if found.count == 0 => None,
                        found => Some((
                            repository.repository_id.clone(),
                            candidate.relative_path.clone(),
                            found,
                        )),
                    }
                },
            )
            .flatten_iter()
            .collect::<Vec<_>>();
        let found = read.iter().filter_map(|(_, _, found)| found.as_ref().ok());
        found_count += found.map(|found| found.count).sum::<usize>();
        searched.extend(read);
        files = rest;
        count *= 2;
    }
    if is_cancelled() {
        return Err(FriggError::Internal("search work cancelled".to_owned()));
    }
    if !outdated.is_empty() {
        FilePiecesStore::of_process().collect(outdated, listed_at);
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

/// Searches the blocks of a large file that may match, on all threads.
pub(super) fn search_blocks(
    pattern: &LinePattern,
    root: &Path,
    candidate: &SearchCandidateFile,
    known: &KnownBlocks,
    limit: usize,
    buffer: &mut Vec<u8>,
) -> io::Result<FileMatchSummary> {
    let found = known.lines.par_iter().map_init(Vec::new, |buffer, lines| {
        known.read(root, &candidate.absolute_path, lines, buffer)?;
        Some(search_content(pattern, buffer, lines.first, limit))
    });
    let Some(found) = found.collect::<Option<Vec<_>>>() else {
        return read_and_search(pattern, root, candidate, limit, buffer);
    };
    let mut all = FileMatchSummary::default();
    for found in found {
        all.count += found.count;
        let missing = limit - all.retained.len();
        all.retained
            .extend(found.retained.into_iter().take(missing));
    }
    Ok(all)
}

fn read_and_search(
    pattern: &LinePattern,
    root: &Path,
    candidate: &SearchCandidateFile,
    limit: usize,
    buffer: &mut Vec<u8>,
) -> io::Result<FileMatchSummary> {
    read_file(root, &candidate.absolute_path, buffer)?;
    Ok(search_file(
        pattern,
        &candidate.relative_path,
        buffer,
        limit,
    ))
}

fn read_file(root: &Path, path: &Path, buffer: &mut Vec<u8>) -> io::Result<()> {
    buffer.clear();
    // `take` hides the file from the standard library, which would ask for its size first.
    workspace_file::open(root, path)?
        .take(u64::MAX)
        .read_to_end(buffer)?;
    Ok(())
}

/// The text of a file as a search sees it.
pub(super) fn searched_text<'a>(path: &str, content: &'a [u8]) -> Cow<'a, str> {
    match decode(without_byte_order_mark(content)) {
        Cow::Borrowed(text) => scrub_search_content(path, text),
        Cow::Owned(text) => {
            let scrubbed = match scrub_search_content(path, &text) {
                Cow::Owned(scrubbed) => Some(scrubbed),
                Cow::Borrowed(_) => None,
            };
            Cow::Owned(scrubbed.unwrap_or(text))
        }
    }
}

/// Text that is not UTF-8 is searched and shown with replacement characters. Whole lines are decoded
/// like the file that they are from.
pub(super) fn decode(content: &[u8]) -> Cow<'_, str> {
    // Checking first is faster than leaving it all to `from_utf8_lossy`.
    std::str::from_utf8(content).map_or_else(|_| String::from_utf8_lossy(content), Cow::Borrowed)
}

pub(super) fn without_byte_order_mark(content: &[u8]) -> &[u8] {
    content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content)
}

/// Counts all matches of a file and keeps the first `limit`.
pub(super) fn search_file(
    pattern: &LinePattern,
    path: &str,
    content: &[u8],
    limit: usize,
) -> FileMatchSummary {
    let content = without_byte_order_mark(content);
    // Scrubbing adds spaces to Markdown files, so those are decoded first.
    if !content.is_empty() && should_scrub_leading_markdown_comment(path) {
        let mut found = FileMatchSummary::default();
        let text = pattern.prepare(searched_text(path, content));
        search_lines(pattern, without_last_line_end(&text), 1, limit, &mut found);
        return found;
    }
    search_content(pattern, content, 1, limit)
}

/// Searches a file or some of its lines. `line` is the number of the first.
fn search_content(
    pattern: &LinePattern,
    content: &[u8],
    mut line: usize,
    limit: usize,
) -> FileMatchSummary {
    let mut found = FileMatchSummary::default();
    if content.is_empty() {
        return found;
    }
    if !pattern.has_required() {
        let text = pattern.prepare(decode(content));
        search_lines(
            pattern,
            without_last_line_end(&text),
            line,
            limit,
            &mut found,
        );
        return found;
    }
    // Most files have no match.
    let Some(mut next) = pattern.find_required(content) else {
        return found;
    };
    if let Ok(text) = std::str::from_utf8(content) {
        let text = pattern.prepare(Cow::Borrowed(text));
        search_lines(
            pattern,
            without_last_line_end(&text),
            line,
            limit,
            &mut found,
        );
        return found;
    }
    // Images and archives are slow to decode, so only the lines that can match are.
    let mut line_start = 0;
    loop {
        let start = memrchr(b'\n', &content[..next]).map_or(0, |end| end + 1);
        let end = memchr(b'\n', &content[next..]).map_or(content.len(), |end| next + end + 1);
        line += memchr_iter(b'\n', &content[line_start..start]).count();
        line_start = start;
        let text = pattern.prepare(String::from_utf8_lossy(&content[start..end]));
        let text = if end == content.len() {
            without_last_line_end(&text)
        } else {
            &text
        };
        search_lines(pattern, text, line, limit, &mut found);
        match pattern.find_required(&content[end..]) {
            Some(place) => next = end + place,
            None => return found,
        }
    }
}

fn without_last_line_end(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

/// Searches one or more whole lines. `line` is the number of the first.
fn search_lines(
    pattern: &LinePattern,
    text: &str,
    mut line: usize,
    limit: usize,
    found: &mut FileMatchSummary,
) {
    let bytes = text.as_bytes();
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
}

#[cfg(test)]
mod tests {
    use super::super::file_pieces::PieceSet;
    use super::*;

    /// Whether the file has a match, and whether its pieces allow one.
    fn matches_and_may_match(pattern: &LinePattern, path: &str, content: &[u8]) -> (bool, bool) {
        let pieces = PieceSet::new().of(searched_text(path, content).as_bytes());
        let may_match = pattern
            .needed()
            .is_none_or(|needed| needed.may_be_in(&pieces));
        (search_file(pattern, path, content, 1).count > 0, may_match)
    }

    #[test]
    fn pieces_never_hide_a_match() {
        for (pattern, text) in [
            // The Kelvin sign and the long s are the same letters as k and s without case.
            ("(?i)task", "a TA\u{17f}\u{212a} here"),
            ("(?i)ta\u{17f}\u{212a}", "a task here"),
            ("ta\u{17f}k", "ta\u{17f}k"),
            ("(?i)éclair", "ÉCLAIR"),
            ("(?i)grüße an", "GRÜẞE AN"),
            ("get(?:Some)?Name", "getName"),
            ("get(?:Some|)Name", "getSomeName"),
            ("spawn|(?:run)*", "nothing"),
            ("gr[ae]y hound", "grey hound"),
            ("fn (?i:MAIN)_loop", "fn main_loop"),
            ("(?i-u:task)", "TASK"),
            ("(?:ab){2}c", "ababc"),
            ("open.*close", "open and close"),
            (r"(?i)\b(?:tests|loader)\b", "The Loader."),
            ("spawn$", "spawn\r\nnext"),
            (r"^\s*end", "x\n  end"),
        ] {
            let pattern = LinePattern::regex(pattern).expect("valid regex");
            let found = matches_and_may_match(&pattern, "a.txt", text.as_bytes());
            assert_eq!(found, (true, true), "{pattern:?} in {text:?}");
        }
        for (query, path, content) in [
            ("spawn", "a.txt", &b"\xef\xbb\xbfspawn"[..]),
            ("\u{fffd}spawn", "a.txt", b"\xffspawn"),
            ("spawn", "a.txt", b"\xe2\x84spawn\xc5"),
            // A comment in front of a Markdown file is searched as spaces.
            ("   # Title", "a.md", b"<!-- note --># Title"),
        ] {
            let found = matches_and_may_match(&LinePattern::literal(query), path, content);
            assert_eq!(found, (true, true), "{query:?} in {content:?}");
        }
    }

    #[test]
    fn data_that_is_not_text_is_searched_line_by_line() {
        let content = b"\xff\xfe no\r\n\xe2\x84 Bar\xff bar\r\n\r\nba\xffr\nfoo\r\0BAR\r\n";
        let rows = |pattern: &str| {
            let pattern = LinePattern::regex(pattern).expect("valid regex");
            let found = search_file(&pattern, "a.png", content, 2);
            let rows = found.retained.into_iter();
            let rows = rows.map(|row| (row.line, row.column, row.excerpt.to_string()));
            (found.count, rows.collect::<Vec<_>>())
        };
        let second = "\u{fffd} Bar\u{fffd} bar".to_owned();
        assert_eq!(
            rows("(?i)bar"),
            (3, vec![(2, 5, second.clone()), (2, 12, second.clone())])
        );
        let last = "foo\r\0BAR".to_owned();
        assert_eq!(rows("bar$|foo"), (2, vec![(2, 12, second), (5, 1, last)]));
    }

    #[test]
    fn pieces_rule_out_files_without_the_text() {
        let source = b"fn load(config: &Config) -> Settings { Settings::from(config) }";
        for pattern in [
            "(?i)configuration",
            "^spawn",
            "spawn|configuration",
            "Settings(?:::new)?Builder",
        ] {
            let pattern = LinePattern::regex(pattern).expect("valid regex");
            let found = matches_and_may_match(&pattern, "a.rs", source);
            assert_eq!(found, (false, false), "{pattern:?}");
        }
    }
}
