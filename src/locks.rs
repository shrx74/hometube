//! Locks that still open after a thread failed while it held them.
//!
//! With the ordinary ones a single failed download or picture ends the whole app: whoever takes the
//! lock next fails as well, and in the end that is the window. What is kept behind them here is
//! changed in single steps, so it can still be used afterwards.

use std::sync::{MutexGuard, PoisonError, RwLockReadGuard, RwLockWriteGuard, TryLockError};
use std::time::Duration;

#[derive(Debug, Default)]
pub struct Mutex<T>(std::sync::Mutex<T>);

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// None when somebody else holds it right now.
    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        match self.0.try_lock() {
            Ok(held) => Some(held),
            Err(TryLockError::Poisoned(p)) => Some(p.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct RwLock<T>(std::sync::RwLock<T>);

impl<T> RwLock<T> {
    pub const fn new(value: T) -> Self {
        Self(std::sync::RwLock::new(value))
    }

    pub fn read(&self) -> RwLockReadGuard<'_, T> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn write(&self) -> RwLockWriteGuard<'_, T> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Wakes threads that wait for a change to what a `Mutex` guards.
#[derive(Debug, Default)]
pub struct Condvar(std::sync::Condvar);

impl Condvar {
    pub const fn new() -> Self {
        Self(std::sync::Condvar::new())
    }

    pub fn notify_one(&self) {
        self.0.notify_one();
    }

    pub fn notify_all(&self) {
        self.0.notify_all();
    }

    pub fn wait<'a, T>(&self, held: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
        self.0.wait(held).unwrap_or_else(PoisonError::into_inner)
    }

    /// Goes on after this long too, without a change.
    pub fn wait_timeout<'a, T>(
        &self,
        held: MutexGuard<'a, T>,
        longest: Duration,
    ) -> MutexGuard<'a, T> {
        self.0
            .wait_timeout(held, longest)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    /// Waits as long as `busy` says so, and no longer than this.
    pub fn wait_timeout_while<'a, T>(
        &self,
        held: MutexGuard<'a, T>,
        longest: Duration,
        busy: impl FnMut(&mut T) -> bool,
    ) -> MutexGuard<'a, T> {
        self.0
            .wait_timeout_while(held, longest, busy)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_thread_that_fails_does_not_take_the_others_along() {
        let (one, many) = (Arc::new(Mutex::new(1)), Arc::new(RwLock::new(1)));
        let (a, b) = (one.clone(), many.clone());
        let failed = std::thread::spawn(move || {
            let (mut a, mut b) = (a.lock(), b.write());
            (*a, *b) = (2, 2);
            panic!("this belongs to the test");
        });
        assert!(failed.join().is_err());
        assert_eq!((*one.lock(), *many.read()), (2, 2));
        *many.write() += 1;
        assert_eq!(*many.read(), 3);
        assert_eq!(one.try_lock().as_deref(), Some(&2));
        let bell = Condvar::default();
        assert_eq!(*bell.wait_timeout(one.lock(), Duration::ZERO), 2);
    }
}
