//! Resolves the files that git knows in a repository: `links <root> [state] [links.tsv]`.
//!
//! Continues from the state file if there is one, and replaces it. The links are lines of path,
//! place, `D` or `R`, and symbol, only for files that were resolved now.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Instant, UNIX_EPOCH};

use frigg_scip::{Document, File, update};
use frigg_scip_rust::Rust;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = arguments.next().expect("a directory");
    let state_path = arguments.next();
    let links_path = arguments.next();
    let listed = std::process::Command::new("git")
        .args(["-C", &root, "ls-files", "*.rs", "*Cargo.toml"])
        .output()
        .expect("git should run");
    let listed = String::from_utf8(listed.stdout).expect("paths are text");
    let signature = |path: &str| {
        let data = std::fs::metadata(format!("{root}/{path}")).ok()?;
        let changed = data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some((data.len(), changed.as_nanos() as u64 ^ data.len()))
    };
    let mut files = Vec::new();
    for path in listed.lines() {
        if let Some((bytes, signature)) = signature(path) {
            files.push(File {
                path: path.to_owned(),
                bytes,
                signature,
            });
        }
    }
    files.sort_by(|one, other| one.path.cmp(&other.path));

    let mut out = links_path.map(|path| {
        std::io::BufWriter::new(std::fs::File::create(path).expect("the output should be writable"))
    });
    let start = Instant::now();
    let earlier = state_path
        .as_ref()
        .and_then(|path| std::fs::read(path).ok());
    let read = |path: &str| std::fs::read_to_string(format!("{root}/{path}")).ok();
    let encode = |document: Document| {
        let mut text = String::new();
        for occurrence in &document.occurrences {
            let role = if occurrence.is_definition { 'D' } else { 'R' };
            let (place, symbol) = (
                occurrence.place,
                &document.symbols[occurrence.symbol as usize],
            );
            let _ = writeln!(
                text,
                "{}\t{}\t{}\t{}\t{}\t{role}\t{symbol}",
                document.path,
                place.start_line,
                place.start_column,
                place.end_line,
                place.end_column
            );
        }
        text
    };
    let take = |_: &str, text: Option<String>| match (&mut out, text) {
        (Some(out), Some(text)) => out.write_all(text.as_bytes()),
        _ => Ok(()),
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let earlier = earlier.as_deref();
    let updated = update(&Rust, threads, &files, read, earlier, encode, take);
    let (state, summary) = updated.expect("no error");
    if let Some(path) = state_path {
        std::fs::write(path, &state).expect("the state should be writable");
    }
    let time = start.elapsed();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status
        .lines()
        .find(|line| line.starts_with("VmHWM"))
        .unwrap_or("");
    println!("{time:?} {summary:?} state {} bytes {peak}", state.len());
}
