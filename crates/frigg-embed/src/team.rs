//! Rayon workers spin briefly between encoder steps to avoid sleep and wake-up overhead.
//! Each step waits for completed work, not worker arrivals, so the caller can finish alone.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct Step {
    claimed: AtomicUsize,
    done: AtomicUsize,
}

struct Team<P> {
    steps: Vec<Step>,
    failed: AtomicBool,
    program: P,
}

/// A worker's position in the shared sequence of steps.
pub(crate) struct Member<'a> {
    steps: std::slice::Iter<'a, Step>,
    failed: &'a AtomicBool,
}

/// Runs `program` on up to `most` threads, including the caller.
///
/// All members must call [`Member::share`] with the same counts in the same order, `steps` times.
/// Late workers can still access the program after `run` returns, so it must own its inputs.
pub(crate) fn run(most: usize, steps: usize, program: impl Fn(Member) + Send + Sync + 'static) {
    let team = Arc::new(Team {
        steps: (0..steps).map(|_| Step::default()).collect(),
        failed: AtomicBool::new(false),
        program,
    });
    for _ in 1..rayon::current_num_threads().min(most) {
        let team = Arc::clone(&team);
        // Report work panics on the caller instead of letting Rayon abort the process.
        rayon::spawn(move || drop(catch_unwind(AssertUnwindSafe(|| team.join()))));
    }
    team.join();
    assert!(
        !team.failed.load(Ordering::Acquire),
        "a thread of the team panicked"
    );
}

impl<P: Fn(Member)> Team<P> {
    fn join(&self) {
        (self.program)(Member {
            steps: self.steps.iter(),
            failed: &self.failed,
        });
    }
}

impl Member<'_> {
    /// Runs each index in `0..count` once across the team, then waits for the step to finish.
    pub(crate) fn share(&mut self, count: usize, mut work: impl FnMut(usize)) {
        /// Count panicking work as complete to unblock the other workers.
        struct Done<'a>(&'a AtomicUsize, &'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.1.store(true, Ordering::Release);
                }
                self.0.fetch_add(1, Ordering::Release);
            }
        }

        let step = self.steps.next().expect("the team knows its steps");
        loop {
            let number = step.claimed.fetch_add(1, Ordering::Relaxed);
            if number >= count {
                break;
            }
            let _done = Done(&step.done, self.failed);
            work(number);
        }
        let mut waits = 0;
        while step.done.load(Ordering::Acquire) < count {
            waits += 1;
            if waits < 1000 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc;

    use super::*;

    fn logged() -> Vec<(usize, usize)> {
        let log = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&log);
        run(9, 50, move |mut member| {
            for step in 0..50 {
                member.share(step % 7, |number| {
                    shared.lock().expect("log").push((step, number));
                });
            }
        });
        let log = log.lock().expect("log");
        log.clone()
    }

    #[test]
    fn team_does_all_work_of_a_step_before_the_next() {
        let mut log = logged();
        assert!(log.is_sorted_by_key(|(step, _)| *step));
        log.sort_unstable();
        let expected = (0..50).flat_map(|step| (0..step % 7).map(move |number| (step, number)));
        assert!(log.into_iter().eq(expected));
    }

    #[test]
    fn team_does_not_wait_for_busy_threads() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .expect("pool");
        // The other thread of the pool stays busy until the team is done.
        let (finish, finished) = mpsc::channel::<()>();
        let (start, started) = mpsc::channel();
        pool.spawn(move || {
            start.send(()).expect("test should wait");
            let _ = finished.recv();
        });
        started.recv().expect("thread should start");
        assert_eq!(pool.install(logged).len(), 147);
        drop(finish);
    }

    #[test]
    fn team_passes_a_panic_on_and_does_not_hang() {
        let result = catch_unwind(|| {
            run(9, 2, |mut member| {
                member.share(3, |number| assert_ne!(number, 1));
                member.share(3, |_| {});
            });
        });
        assert!(result.is_err());
    }
}
