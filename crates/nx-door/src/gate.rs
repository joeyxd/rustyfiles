//! A number of places: a look takes one and gives it back when it ends.

use std::sync::Arc;
use std::time::Instant;

use parking_lot::{Condvar, Mutex};

#[derive(Clone)]
pub struct Gate(Arc<(Mutex<usize>, Condvar)>);

/// A place taken; dropping it (a panic drops it too) frees it.
pub struct Place(Gate);

impl Gate {
    pub fn new(places: usize) -> Self {
        Self(Arc::new((Mutex::new(places), Condvar::new())))
    }

    /// Waits for a place until `until`; a time already past asks once.
    pub fn enter(&self, until: Instant) -> Option<Place> {
        let (free, freed) = &*self.0;
        let mut free = free.lock();
        while *free == 0 {
            if freed.wait_until(&mut free, until).timed_out() && *free == 0 {
                return None;
            }
        }
        *free -= 1;
        Some(Place(self.clone()))
    }

    #[cfg(test)]
    pub fn free(&self) -> usize {
        *self.0.0.lock()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let (free, freed) = &*self.0.0;
        *free.lock() += 1;
        freed.notify_one();
    }
}
