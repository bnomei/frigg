//! Resolve Git-tracked TypeScript sources with
//! `links <root> [threads] [state] [links.tsv] [declarations.tsv]`.
//!
//! Reuses and replaces the state file. Change detection uses modification time and size,
//! so pass `-` for state to force a fresh run if an edit preserves both.
//! Pass `-` to skip either output. Output covers only files resolved this run.
//! Links give path, range, `D` (definition) or `R` (reference), and symbol.
//! Declarations give path, symbol, kind, name, implemented symbols separated by `|`, and type.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Instant, UNIX_EPOCH};

use frigg_scip::{Document, File, Language, update};
use frigg_scip_typescript::TypeScript;

fn lines(document: &Document) -> (String, String) {
    let symbol = |number: u32| document.symbols[number as usize].as_str();
    let mut links = String::new();
    for occurrence in &document.occurrences {
        let role = if occurrence.is_definition { 'D' } else { 'R' };
        let place = occurrence.place;
        let _ = writeln!(
            links,
            "{}\t{}\t{}\t{}\t{}\t{role}\t{}",
            document.path,
            place.start_line,
            place.start_column,
            place.end_line,
            place.end_column,
            symbol(occurrence.symbol),
        );
    }
    let mut declarations = String::new();
    for declaration in &document.declarations {
        let implements = declaration.implements.iter().map(|number| symbol(*number));
        let _ = writeln!(
            declarations,
            "{}\t{}\t{:?}\t{}\t{}\t{}",
            document.path,
            symbol(declaration.symbol),
            declaration.kind,
            declaration.name,
            implements.collect::<Vec<_>>().join("|"),
            declaration.of_type.map_or("", symbol),
        );
    }
    (links, declarations)
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = arguments.next().expect("a directory");
    let threads = arguments.next().and_then(|count| count.parse().ok());
    let mut path = || arguments.next().filter(|path| path != "-");
    let (state_path, links_path, declarations_path) = (path(), path(), path());
    let listed = std::process::Command::new("git")
        .args(["-C", &root, "ls-files"])
        .output()
        .expect("git should run");
    let listed = String::from_utf8(listed.stdout).expect("paths are text");
    let mut files = Vec::new();
    for path in listed.lines() {
        if TypeScript.role(path).is_none() {
            continue;
        }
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
    files.dedup_by(|one, other| one.path == other.path);

    let writer = |path: Option<String>| {
        path.map(|path| {
            let file = std::fs::File::create(path).expect("the output should be writable");
            std::io::BufWriter::new(file)
        })
    };
    let (mut links, mut declarations) = (writer(links_path), writer(declarations_path));
    let start = Instant::now();
    let earlier = state_path
        .as_ref()
        .and_then(|path| std::fs::read(path).ok());
    let (state, summary) = update(
        &TypeScript,
        threads.unwrap_or(8),
        &files,
        |path| std::fs::read_to_string(format!("{root}/{path}")).ok(),
        earlier.as_deref(),
        |document| lines(&document),
        |_, texts| {
            if let Some((one, other)) = texts {
                for (out, text) in [(&mut links, one), (&mut declarations, other)] {
                    if let Some(out) = out {
                        out.write_all(text.as_bytes())?;
                    }
                }
            }
            Ok(())
        },
    )
    .expect("nothing else can fail");
    let time = start.elapsed();
    if let Some(path) = state_path {
        std::fs::write(path, &state).expect("the state should be writable");
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.lines().find(|line| line.starts_with("VmHWM"));
    let peak = peak.map_or("", |line| line.trim_start_matches("VmHWM:").trim());
    println!(
        "{time:?} {summary:?} state {} bytes, peak {peak}",
        state.len()
    );
}
