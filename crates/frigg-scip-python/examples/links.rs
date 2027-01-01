//! Index tracked Python files: `links <root> [state] [links.tsv]`.
//!
//! Reads and replaces optional state (`-` disables it). Reuse assumes edits change the
//! modification time or file size. The TSV covers only newly resolved files:
//! path, range, role (`D` definition, `R` reference, `I` implementation) and symbol. `I` pairs
//! the definition range with the implemented symbol. `SHOW=<path>` prints the matching document.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Instant, UNIX_EPOCH};

use frigg_scip::{Document, File, Language, update};
use frigg_scip_python::Python;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = arguments.next().expect("a directory");
    let state_path = arguments.next().filter(|path| path != "-");
    let links_path = arguments.next();
    let show = std::env::var("SHOW").ok();
    let threads = std::env::var("THREADS").ok();
    let threads = threads
        .and_then(|threads| threads.parse().ok())
        .unwrap_or(0);
    let listed = std::process::Command::new("git")
        .args(["-C", &root, "ls-files", "-z"])
        .output()
        .expect("git should run");
    let listed = String::from_utf8(listed.stdout).expect("paths are text");
    let mut files = Vec::new();
    for path in listed
        .split('\0')
        .filter(|path| Python.role(path).is_some())
    {
        let Ok(data) = std::fs::metadata(format!("{root}/{path}")) else {
            continue;
        };
        let changed = data.modified().expect("files have times");
        let changed = changed.duration_since(UNIX_EPOCH).expect("after 1970");
        files.push(File {
            path: path.to_owned(),
            bytes: data.len(),
            signature: changed.as_nanos() as u64 ^ data.len(),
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
    let read = |path: &str| std::fs::read_to_string(format!("{root}/{path}")).ok();
    let encode = |document: Document| {
        if show.as_deref() == Some(&document.path) {
            print!("{document}");
        }
        let mut text = String::new();
        let mut line = |place: frigg_scip::Place, role: char, symbol: u32| {
            let _ = writeln!(
                text,
                "{}\t{}\t{}\t{}\t{}\t{role}\t{}",
                document.path,
                place.start_line,
                place.start_column,
                place.end_line,
                place.end_column,
                document.symbols[symbol as usize]
            );
        };
        let declarations = document.declarations.iter();
        let declarations = declarations.map(|declaration| (declaration.symbol, declaration));
        let declarations = declarations.collect::<std::collections::HashMap<_, _>>();
        for occurrence in &document.occurrences {
            let role = if occurrence.is_definition { 'D' } else { 'R' };
            line(occurrence.place, role, occurrence.symbol);
            if let Some(declaration) = declarations.get(&occurrence.symbol)
                && occurrence.is_definition
            {
                for base in &declaration.implements {
                    line(occurrence.place, 'I', *base);
                }
            }
        }
        text
    };
    let take = |_: &str, text: Option<String>| match (&mut out, text) {
        (Some(out), Some(text)) => out.write_all(text.as_bytes()),
        _ => Ok(()),
    };
    let updated = update(
        &Python,
        threads,
        &files,
        read,
        earlier.as_deref(),
        encode,
        take,
    );
    let (state, summary) = updated.expect("no error");
    if let Some(path) = state_path {
        std::fs::write(path, &state).expect("the state should be writable");
    }
    let time = start.elapsed();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.lines().find(|line| line.starts_with("VmHWM"));
    let peak = peak.unwrap_or_default();
    println!("{time:?} {summary:?} state {} bytes {peak}", state.len());
}
