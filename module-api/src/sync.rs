use std::sync::{Mutex, MutexGuard};

/// Takes a mutex, recovering it if a previous holder panicked.
///
/// `.lock().unwrap()` escalates one transient panic into a permanent
/// outage: the mutex stays poisoned, so every later reader panics too. In
/// this app that means a worker thread's panic takes the UI thread down on
/// its next refresh, over and over, until the process is killed.
///
/// Every mutex in this workspace guards either a plain cached snapshot with
/// no invariant spanning more than one assignment, or a value (a `Weak`, an
/// `Option<JoinHandle>`) with no invalid state at all. None of them can be
/// left half-updated by a panic, so recovering is safe - and a stale
/// reading always beats an unusable app.
pub fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn returns_the_guard_for_a_healthy_mutex() {
        let mutex = Mutex::new(41);
        *lock_or_recover(&mutex) += 1;
        assert_eq!(*lock_or_recover(&mutex), 42);
    }

    #[test]
    fn recovers_the_value_after_a_holder_panicked() {
        let mutex = Arc::new(Mutex::new(vec!["kept"]));

        // Poison it: panic on another thread while the lock is held.
        let poisoner = Arc::clone(&mutex);
        let result = std::thread::spawn(move || {
            let _guard = poisoner.lock().unwrap();
            panic!("deliberate panic while holding the lock");
        })
        .join();
        assert!(result.is_err(), "the spawned thread must have panicked");
        assert!(mutex.is_poisoned(), "the mutex must now be poisoned");

        // The whole point: the value is still readable.
        assert_eq!(*lock_or_recover(&mutex), vec!["kept"]);
    }
}
