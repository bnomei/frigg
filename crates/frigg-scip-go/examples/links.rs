//! Index tracked Go files: `links <root> [state] [links.tsv]`.
//!
//! Reads and replaces optional state (`-` disables it). The TSV covers only newly resolved files:
//! path, range, role and symbol. Definitions (`D`) and references (`R`) use source ranges;
//! implementations (`I`) use a zero range and append the implemented symbol.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Instant, UNIX_EPOCH};

use frigg_scip::{Document, File, update};
use frigg_scip_go::Go;

fn lines(document: Document) -> String {
    let mut text = String::new();
    let path = &document.path;
    let symbol = |number: u32| &document.symbols[number as usize];
    for occurrence in &document.occurrences {
        let role = if occurrence.is_definition { 'D' } else { 'R' };
        let (place, symbol) = (occurrence.place, symbol(occurrence.symbol));
        let (start, end) = (place.start_column, place.end_column);
        let (line, last) = (place.start_line, place.end_line);
        let _ = writeln!(
            text,
            "{path}\t{line}\t{start}\t{last}\t{end}\t{role}\t{symbol}"
        );
    }
    for declaration in &document.declarations {
        for implemented in &declaration.implements {
            let (own, other) = (symbol(declaration.symbol), symbol(*implemented));
            let _ = writeln!(text, "{path}\t0\t0\t0\t0\tI\t{own}\t{other}");
        }
    }
    text
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = arguments.next().expect("a directory");
    let state_path = arguments.next().filter(|path| path != "-");
    let links_path = arguments.next();
    let listed = std::process::Command::new("git")
        .args(["-C", &root, "ls-files", "-z", "*.go", "*go.mod", "*go.work"])
        .output()
        .expect("git should run");
    let listed = String::from_utf8(listed.stdout).expect("paths are text");
    let mut files = Vec::new();
    for path in listed.split_terminator('\0') {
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
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let start = Instant::now();
    let earlier = state_path.as_ref();
    let earlier = earlier.and_then(|path| std::fs::read(path).ok());
    let read = |path: &str| std::fs::read_to_string(format!("{root}/{path}")).ok();
    let has_output = out.is_some();
    let encode = |document: Document| match has_output {
        true => lines(document),
        false => String::new(),
    };
    let take = |_: &str, text: Option<String>| match (&mut out, text) {
        (Some(out), Some(text)) => out.write_all(text.as_bytes()),
        _ => Ok(()),
    };
    let updated = update(&Go, threads, &files, read, earlier.as_deref(), encode, take);
    let (state, summary) = updated.expect("the output should be writable");
    if let Some(path) = state_path {
        std::fs::write(path, &state).expect("the state should be writable");
    }
    let time = start.elapsed();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.lines().find(|line| line.starts_with("VmHWM"));
    let peak = peak.unwrap_or_default();
    println!("{time:?} {summary:?} state {} bytes {peak}", state.len());
}
