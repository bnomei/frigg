//! Extracts Tree-sitter parse and lexer tables for Frigg's Rust runtime without
//! compiling the generated C parser. External scanners remain handwritten Rust.
//!
//! `crates/grammars/update.sh` runs `frigg-grammar-convert <parser.c> <directory>`
//! to write or replace `tables.bin` in an existing grammar directory.

mod blob;
mod grammar;
mod lex_table;
mod lexer;
mod token;

use std::path::Path;
use std::process::ExitCode;

use grammar::Grammar;

type Result<T> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let [parser, directory] = arguments.as_slice() else {
        eprintln!("usage: frigg-grammar-convert <parser.c> <directory>");
        return ExitCode::from(2);
    };
    match convert(Path::new(parser), Path::new(directory)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {error}", Path::new(parser).display());
            ExitCode::FAILURE
        }
    }
}

fn convert(parser: &Path, directory: &Path) -> Result<()> {
    let source = std::fs::read_to_string(parser).map_err(|error| error.to_string())?;
    let grammar = Grammar::read(&source)?;
    let tables = blob::write_tables(&grammar)?;
    let path = directory.join("tables.bin");
    std::fs::write(&path, &tables).map_err(|error| format!("{}: {error}", path.display()))?;
    println!(
        "{}: {} states, {} symbols, {} bytes of tables",
        grammar.function,
        grammar.state_count,
        grammar.symbol_count,
        tables.len()
    );
    Ok(())
}
