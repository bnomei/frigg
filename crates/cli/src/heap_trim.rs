//! Gives memory that finished work has freed back to the operating system.
//!
//! glibc keeps freed memory in up to eight arenas per core. Searches and index runs free hundreds
//! of megabytes on many threads, so a busy server held gigabytes that nothing used. The other
//! release targets use other allocators and need no trimming.

use std::time::{Duration, Instant};

const SERVER_INTERVAL: Duration = Duration::from_secs(5);
/// An index run is over in seconds and frees most of its memory on the way.
const INDEX_INTERVAL: Duration = Duration::from_millis(500);
/// RSS does not show how much was freed, but only work frees memory. An idle server is left alone.
const TRIM_AFTER_CPU_TIME: Duration = Duration::from_millis(100);

/// Starts the thread that trims the heap of a long-running server.
pub fn start_for_server() -> std::io::Result<()> {
    // malloc_trim skips the free block at the end of every arena but the first. glibc returns such
    // a block itself above a threshold, but raises the threshold to as much as 64 MB unless it is
    // set.
    set(libc::M_TRIM_THRESHOLD, 128 << 10);
    start(SERVER_INTERVAL)
}

/// Starts the thread that trims the heap of a command that indexes and then ends.
pub fn start_for_index_run() -> std::io::Result<()> {
    // Setting anything stops glibc from raising its limits, so blocks from 128 KB on are returned
    // when they are free. A few megabytes at the end of every arena save the time of asking for
    // memory in small steps.
    set(libc::M_TOP_PAD, 8 << 20);
    start(INDEX_INTERVAL)
}

fn start(interval: Duration) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("frigg-heap-trim".to_owned())
        .spawn(move || {
            let mut trimmed_at = cpu_time();
            loop {
                std::thread::sleep(interval);
                if cpu_time() < trimmed_at + TRIM_AFTER_CPU_TIME {
                    continue;
                }
                let before = resident_bytes();
                let started = Instant::now();
                trim();
                tracing::debug!(
                    before_mb = before >> 20,
                    after_mb = resident_bytes() >> 20,
                    duration_ms = started.elapsed().as_millis() as u64,
                    "trimmed heap"
                );
                trimmed_at = cpu_time();
            }
        })?;
    Ok(())
}

#[allow(unsafe_code)]
fn set(parameter: libc::c_int, value: libc::c_int) {
    // SAFETY: mallopt takes no pointers and locks the allocator while it changes the setting.
    unsafe { libc::mallopt(parameter, value) };
}

/// Takes about 10 ms for a heap of 400 MB.
#[allow(unsafe_code)]
pub(crate) fn trim() {
    // SAFETY: malloc_trim takes no pointers and locks each arena while it works on it.
    unsafe { libc::malloc_trim(0) };
}

/// CPU time that all threads of this process have used.
#[allow(unsafe_code)]
fn cpu_time() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the pointer is valid for the call, which only writes the timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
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
