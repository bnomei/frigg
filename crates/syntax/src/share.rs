//! The memory of all parses that run at the same time.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// What parses take together before one of them waits. Few ordinary files need more than 30 MB, and
/// a parse can take more than this alone. Tests wait earlier, because their files are smaller.
const SHARED_BYTES: usize = if cfg!(debug_assertions) {
    4 << 20
} else {
    512 << 20
};

struct Shared {
    /// What the shares have together.
    used_bytes: usize,
    /// Whether a parse may take all that it needs. It waits for nothing, so it ends, and then the next
    /// one can go on, also if all threads wait.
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

/// What one parse may take. A parse that finds no room waits for others and then goes on, so whether
/// a file has a tree does not depend on them.
#[derive(Default)]
pub(crate) struct Share {
    bytes: usize,
    is_unlimited: bool,
}

impl Share {
    /// Lets the parse take `bytes` in all.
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
        // Most files are too small for a share.
        if self.bytes == 0 && !self.is_unlimited {
            return;
        }
        let mut shared = shared();
        shared.used_bytes -= self.bytes;
        shared.is_unlimited &= !self.is_unlimited;
        HAS_ROOM.notify_all();
    }
}
