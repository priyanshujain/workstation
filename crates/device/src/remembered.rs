use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub struct Remembered<T> {
    value: Mutex<Option<(Instant, T)>>,
    keep: Duration,
}

impl<T: Clone> Remembered<T> {
    pub const fn for_a_while(keep: Duration) -> Self {
        Self {
            value: Mutex::new(None),
            keep,
        }
    }

    pub fn get_or(&self, read: impl FnOnce() -> T) -> T {
        self.get_unless(|_| false, read)
    }

    pub fn get_unless(&self, outdated: impl FnOnce(&T) -> bool, read: impl FnOnce() -> T) -> T {
        let mut value = self.lock();
        if let Some((at, known)) = value.as_ref()
            && at.elapsed() < self.keep
            && !outdated(known)
        {
            return known.clone();
        }
        let fresh = read();
        *value = Some((Instant::now(), fresh.clone()));
        fresh
    }

    pub fn forget(&self) {
        self.lock().take();
    }

    fn lock(&self) -> MutexGuard<'_, Option<(Instant, T)>> {
        self.value
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
