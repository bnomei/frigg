//! Gives memory that finished work has freed back to the operating system.
//!
//! glibc keeps freed memory in up to eight arenas per core. Searches and index runs free hundreds
//! of megabytes on many threads, so a busy server held gigabytes that nothing used. The other
//! release targets use other allocators and need no trimming.

use std::time::{Duration, Instant};

const CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// Trimming walks every free block, so it waits until this much memory came back since the last one.
const TRIM_AFTER_GROWTH_BYTES: usize = 64 * 1024 * 1024;

/// Starts the thread that trims the heap of a long-running server.
pub(crate) fn start() -> std::io::Result<()> {
    release_arena_ends();
    std::thread::Builder::new()
        .name("frigg-heap-trim".to_owned())
        .spawn(|| {
            let mut floor = resident_bytes();
            loop {
                std::thread::sleep(CHECK_INTERVAL);
                let before = resident_bytes();
                if before > floor + TRIM_AFTER_GROWTH_BYTES {
                    let started = Instant::now();
                    trim();
                    floor = resident_bytes();
                    tracing::debug!(
                        before_mb = before >> 20,
                        after_mb = floor >> 20,
                        duration_ms = started.elapsed().as_millis() as u64,
                        "trimmed heap"
                    );
                } else {
                    floor = floor.min(before);
                }
            }
        })?;
    Ok(())
}

/// malloc_trim skips the free block at the end of every arena but the first. glibc returns such a
/// block itself above a threshold, but raises the threshold to as much as 64 MB unless it is set.
#[allow(unsafe_code)]
fn release_arena_ends() {
    // SAFETY: mallopt takes no pointers and locks the allocator while it changes the setting.
    unsafe { libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024) };
}

#[allow(unsafe_code)]
fn trim() {
    // SAFETY: malloc_trim takes no pointers and locks each arena while it works on it.
    unsafe { libc::malloc_trim(0) };
}

fn resident_bytes() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let line = status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))?;
            line.split_whitespace().next()?.parse::<usize>().ok()
        })
        .map_or(0, |kilobytes| kilobytes * 1024)
}
