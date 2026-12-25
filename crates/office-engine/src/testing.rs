//! What the tests of several crates share.

use std::fmt::Debug;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Checks each of a random test's cases, as many at once as there are cores, and says which fail.
/// A case makes its own random numbers, so what it does doesn't depend on the others.
pub fn each_case<T: Copy + Send + Sync + Debug>(cases: impl IntoIterator<Item = T>, check: impl Fn(T) + Sync) {
    let cases: Vec<T> = cases.into_iter().collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(cases.len());
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(&case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if catch_unwind(AssertUnwindSafe(|| check(case))).is_err() {
                        failed.lock().unwrap().push(case);
                    }
                }
            });
        }
    });
    // (All of them, to say which fail.)
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "{} of {} cases fail: {:?}", failed.len(), cases.len(), &failed[..failed.len().min(20)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_case_is_checked_once_and_the_failing_ones_are_named() {
        let seen = Mutex::new(Vec::new());
        each_case(0..100, |n| seen.lock().unwrap().push(n));
        let mut seen = seen.into_inner().unwrap();
        seen.sort_unstable();
        assert_eq!(seen, (0..100).collect::<Vec<_>>());
        let failure = catch_unwind(|| each_case(0..100, |n| assert_ne!(n, 42))).unwrap_err();
        assert_eq!(failure.downcast_ref::<String>().unwrap(), "1 of 100 cases fail: [42]");
        each_case(0..0, |_: u32| unreachable!());
    }
}
