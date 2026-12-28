//! What a parser keeps after a file. This is a test of its own because it counts the allocations of
//! the whole process.
#![allow(clippy::unwrap_used, unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use frigg_syntax::Parser;

struct Counting;

static HELD_BYTES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: `System` does all the work.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: The caller keeps the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        HELD_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: The caller keeps the contract of `dealloc`.
        unsafe { System.dealloc(memory, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Frigg keeps a parser for each thread and grammar.
#[test]
fn a_parser_keeps_little_memory_after_a_large_file() {
    let blocks: String = (0..200).map(|i| " ".repeat(i) + "if a:\n").collect();
    for (language, source) in [
        (
            frigg_grammar_rust::LANGUAGE,
            format!("fn f() {{ {}1{} }}", "(".repeat(40_000), ")".repeat(40_000)),
        ),
        // The scanner keeps the 200 open blocks for each token of a string.
        (
            frigg_grammar_python::LANGUAGE,
            blocks + &" ".repeat(200) + "a = [" + &"'b', ".repeat(10_000) + "]\n",
        ),
    ] {
        let mut parser = Parser::new(language.into());
        drop(parser.parse("a").unwrap());
        let before = HELD_BYTES.load(Ordering::Relaxed);
        drop(parser.parse(&source).unwrap());
        let kept = HELD_BYTES.load(Ordering::Relaxed) - before;
        assert!(kept < 5 << 20, "{kept} bytes after {}...", &source[..20]);
    }
}
