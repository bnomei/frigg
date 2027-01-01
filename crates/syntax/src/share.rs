//! Shared memory budget for concurrent parses. Reservations track the highest
//! compaction threshold requested since the first compaction, not heap usage.
//! Dropping a parse's [`Share`] releases its reservation and wakes waiting parsers.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// Soft limit on total reservations. Debug builds use a lower limit to exercise contention.
const SHARED_BYTES: usize = if cfg!(debug_assertions) {
    4 << 20
} else {
    512 << 20
};

struct Shared {
    used_bytes: usize,
    /// Allow one parse to exceed the shared budget to prevent deadlock.
    is_unlimited: bool,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    used_bytes: 0,
    is_unlimited: false,
});
static HAS_ROOM: Condvar = Condvar::new();

fn shared() -> MutexGuard<'static, Shared> {
    // Nothing that runs under the lock can panic.
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Per-parse reservation. Contention delays a parse rather than changing its result.
#[derive(Default)]
pub(crate) struct Share {
    bytes: usize,
    is_unlimited: bool,
}

impl Share {
    /// Wait for room to grow to `bytes` unless this parse can bypass the limit.
    pub(crate) fn grow(&mut self, bytes: usize) {
        if bytes <= self.bytes || self.is_unlimited {
            return;
        }
        let more = bytes - self.bytes;
        let mut shared = shared();
        while shared.used_bytes + more > SHARED_BYTES {
            if !shared.is_unlimited {
                (shared.is_unlimited, self.is_unlimited) = (true, true);
                return;
            }
            shared = HAS_ROOM
                .wait(shared)
                .unwrap_or_else(PoisonError::into_inner);
        }
        shared.used_bytes += more;
        self.bytes = bytes;
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        if self.bytes == 0 && !self.is_unlimited {
            return;
        }
        let mut shared = shared();
        shared.used_bytes -= self.bytes;
        shared.is_unlimited &= !self.is_unlimited;
        HAS_ROOM.notify_all();
    }
}
