//! Resolves the files that git knows in a repository: `links <root> [state] [links.tsv]`.
//!
//! Continues from the state file if there is one, and replaces it. Only files that were resolved
//! now are in the output. Its lines are the path, the place, `D` for a definition or `R` for a
//! reference, and the symbol. After those, `I` and `T` stand between a symbol of the file and one
//! that it implements or whose type it has.

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Instant, UNIX_EPOCH};

use frigg_scip::{Document, File, Language, update};
use frigg_scip_jvm::Jvm;

fn text(document: &Document) -> String {
    let mut text = String::new();
    let symbol = |number: u32| &document.symbols[number as usize];
    for occurrence in &document.occurrences {
        let place = occurrence.place;
        let _ = writeln!(
            text,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            document.path,
            place.start_line,
            place.start_column,
            place.end_line,
            place.end_column,
            if occurrence.is_definition { 'D' } else { 'R' },
            symbol(occurrence.symbol),
        );
    }
    for declaration in &document.declarations {
        let implements = declaration.implements.iter().map(|other| ('I', other));
        let ty = declaration.of_type.iter().map(|other| ('T', other));
        for (kind, other) in implements.chain(ty) {
            let own = symbol(declaration.symbol);
            let _ = writeln!(text, "{}\t{own}\t{kind}\t{}", document.path, symbol(*other));
        }
    }
    text
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let root = arguments.next().expect("a directory");
    let state_path = arguments.next();
    let links_path = arguments.next();
    let listed = std::process::Command::new("git")
        .args(["-C", &root, "ls-files"])
        .output()
        .expect("git should run");
    let listed = String::from_utf8(listed.stdout).expect("paths are text");
    let file = |path: &str| {
        let data = std::fs::metadata(format!("{root}/{path}")).ok()?;
        let changed = data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(File {
            path: path.to_owned(),
            bytes: data.len(),
            signature: changed.as_nanos() as u64,
        })
    };
    let paths = listed.lines().filter(|path| Jvm.role(path).is_some());
    let mut files = paths.filter_map(file).collect::<Vec<_>>();
    files.sort_by(|one, other| one.path.cmp(&other.path));

    let mut out = links_path.map(|path| {
        std::io::BufWriter::new(std::fs::File::create(path).expect("the output should be writable"))
    });
    let earlier = state_path.as_ref().filter(|path| *path != "-");
    let earlier = earlier.and_then(|path| std::fs::read(path).ok());
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let start = Instant::now();
    let updated = update(
        &Jvm,
        threads,
        &files,
        |path| std::fs::read_to_string(format!("{root}/{path}")).ok(),
        earlier.as_deref(),
        |document| text(&document),
        |_, text| match (&mut out, text) {
            (Some(out), Some(text)) => out.write_all(text.as_bytes()),
            _ => Ok(()),
        },
    );
    let (state, summary) = updated.expect("no error");
    let time = start.elapsed();
    if let Some(path) = state_path.filter(|path| path != "-") {
        std::fs::write(path, &state).expect("the state should be writable");
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.lines().find(|line| line.starts_with("VmHWM"));
    println!(
        "{time:?} {summary:?} state {} bytes {}",
        state.len(),
        peak.unwrap_or_default()
    );
}
