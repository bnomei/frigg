//! Index Git-tracked PHP sources: `links <root> [state] [links.tsv]`.
//!
//! Reuses and replaces the optional state file. The TSV covers only files resolved in
//! this run: path, start and end coordinates, role (`D` or `R`) and symbol. `I` rows
//! omit coordinates and pair a declaration with the symbol it implements.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Instant, UNIX_EPOCH};

use frigg_scip::{Document, File, Language, update};
use frigg_scip_php::Php;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = arguments.next().expect("a directory");
    let state_path = arguments.next();
    let links_path = arguments.next();
    let listed = std::process::Command::new("git")
        .args(["-C", &root, "ls-files", "-z"])
        .output()
        .expect("git should run");
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    let mut files = Vec::new();
    for path in listed.split('\0').filter(|path| Php.role(path).is_some()) {
        let Ok(data) = std::fs::metadata(format!("{root}/{path}")) else {
            continue;
        };
        let changed = data.modified().ok();
        let changed = changed.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        files.push(File {
            path: path.to_owned(),
            bytes: data.len(),
            signature: changed.map_or(0, |time| time.as_nanos() as u64) ^ data.len(),
        });
    }
    files.sort_by(|one, other| one.path.cmp(&other.path));

    let mut out = links_path.map(|path| {
        std::io::BufWriter::new(std::fs::File::create(path).expect("the output should be writable"))
    });
    let start = Instant::now();
    let earlier = state_path
        .as_ref()
        .and_then(|path| std::fs::read(path).ok());
    let read = |path: &str| {
        let bytes = std::fs::read(format!("{root}/{path}")).ok()?;
        // For invalid UTF-8, map each byte to a character instead of discarding the file.
        Some(
            String::from_utf8(bytes)
                .unwrap_or_else(|error| error.into_bytes().into_iter().map(char::from).collect()),
        )
    };
    let encode = |document: Document| {
        let mut text = String::new();
        let symbol = |number: u32| &document.symbols[number as usize];
        for occurrence in &document.occurrences {
            let role = if occurrence.is_definition { 'D' } else { 'R' };
            let place = occurrence.place;
            let _ = writeln!(
                text,
                "{}\t{}\t{}\t{}\t{}\t{role}\t{}",
                document.path,
                place.start_line,
                place.start_column,
                place.end_line,
                place.end_column,
                symbol(occurrence.symbol),
            );
        }
        for declaration in &document.declarations {
            for implemented in &declaration.implements {
                let (from, to) = (symbol(declaration.symbol), symbol(*implemented));
                let _ = writeln!(text, "{}\t\t\t\t\tI\t{from}\t{to}", document.path);
            }
        }
        text
    };
    let take = |_: &str, text: Option<String>| match (&mut out, text) {
        (Some(out), Some(text)) => out.write_all(text.as_bytes()),
        _ => Ok(()),
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let (state, summary) = update(
        &Php,
        threads,
        &files,
        read,
        earlier.as_deref(),
        encode,
        take,
    )
    .expect("no error");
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
