//! Return unused glibc arena memory to the OS after bursts of parallel indexing or search.
//! Choose one startup mode per process. Each call changes allocator settings and spawns
//! a detached thread that runs until process exit.

use std::time::{Duration, Instant};

const SERVER_INTERVAL: Duration = Duration::from_secs(5);
const INDEX_INTERVAL: Duration = Duration::from_millis(500);
// RSS includes freed arena memory. Use process CPU time to skip idle intervals.
const TRIM_AFTER_CPU_TIME: Duration = Duration::from_millis(100);

/// Start periodic heap trimming for a long-running MCP server.
pub fn start_for_server() -> std::io::Result<()> {
    // Pin the automatic trim threshold for arena tails that malloc_trim skips.
    set(libc::M_TRIM_THRESHOLD, 128 << 10);
    start(SERVER_INTERVAL)
}

/// Use a shorter trim interval for one-shot `frigg index` runs.
pub fn start_for_index_run() -> std::io::Result<()> {
    // Setting M_TOP_PAD disables dynamic thresholds but leaves room for bursts of allocations.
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

#[allow(unsafe_code)]
pub(crate) fn trim() {
    // SAFETY: malloc_trim takes no pointers and locks each arena while it works on it.
    unsafe { libc::malloc_trim(0) };
}

/// Cumulative CPU time across all process threads.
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
