//! The memory that a parser takes for a file, and what it keeps after it. This is a test of its own because it counts the allocations of
//! the whole process.
#![allow(clippy::unwrap_used, unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex, MutexGuard, PoisonError};

use frigg_syntax::Parser;

struct Counting;

static HELD_BYTES: AtomicUsize = AtomicUsize::new(0);
static MOST_BYTES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: `System` does all the work.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let held = HELD_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        MOST_BYTES.fetch_max(held + layout.size(), Ordering::Relaxed);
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

/// Lets one test at a time measure.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The most bytes that `work` takes, and what it leaves.
fn bytes_of(work: impl FnOnce()) -> (usize, usize) {
    let before = HELD_BYTES.load(Ordering::Relaxed);
    MOST_BYTES.store(before, Ordering::Relaxed);
    work();
    let most = MOST_BYTES.load(Ordering::Relaxed);
    let after = HELD_BYTES.load(Ordering::Relaxed);
    (most - before, after.saturating_sub(before))
}

/// Frigg keeps a parser for each thread and grammar.
#[test]
fn a_parser_takes_little_memory_and_keeps_less() {
    let _alone = alone();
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
        // Each of the reductions at the end moves all comments, and all have the same lookahead.
        (
            frigg_grammar_rust::LANGUAGE,
            format!(
                "fn f() {{ {}a{}\n}}",
                "!".repeat(3_000),
                "\n//".repeat(3_000)
            ),
        ),
    ] {
        let mut parser = Parser::new(language.into());
        drop(parser.parse("a").unwrap());
        let (most, kept) =
            bytes_of(|| assert!(!parser.parse(&source).unwrap().root_node().has_error()));
        assert!(most < 64 << 20, "{most} bytes for {}...", &source[..20]);
        assert!(kept < 5 << 20, "{kept} bytes after {}...", &source[..20]);
    }
}

/// Nothing closes these blocks, and many of the lines can go on in several ways. So many paths lead
/// from the end of the file to its start, and each has nearly all trees.
#[test]
fn many_ways_to_read_a_file_take_little_memory() {
    let _alone = alone();
    let line = "fn g() {\n".to_owned() + &"let a: B = { ".repeat(590) + "\n";
    let source = line.repeat(20);
    let mut parser = Parser::new(frigg_grammar_blood::LANGUAGE.into());
    let (most, _) = bytes_of(|| drop(parser.parse(&source).unwrap()));
    assert!(most < 50 << 20, "{most} bytes");
}

/// Each of these parses needs more than all together may take in a debug build. So they have to go on
/// one after the other, and each has to end with a tree.
#[test]
#[cfg(debug_assertions)]
fn parses_at_the_same_time_share_their_memory() {
    let _alone = alone();
    let source = ",".repeat(100_000) + "[";
    let parse = || {
        let tree = Parser::new(frigg_grammar_rust::LANGUAGE.into()).parse(&source);
        assert!(!tree.unwrap().parser_gave_up());
    };
    let (one, _) = bytes_of(parse);
    let count = 16;
    let barrier = Barrier::new(count);
    let (most, _) = bytes_of(|| {
        std::thread::scope(|scope| {
            for _ in 0..count {
                scope.spawn(|| {
                    barrier.wait();
                    parse();
                });
            }
        });
    });
    assert!(most < 4 * one, "{most} bytes for {count}, {one} for one");
}
