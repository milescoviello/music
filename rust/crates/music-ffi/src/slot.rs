use std::sync::Mutex;

/// Hands out copies only. A guard in an `if let` lives as long as its body, and a call made there that needed
/// the same lock waited for itself for ever, on the phone's main thread.
pub(crate) struct Slot<T>(Mutex<Option<T>>);

impl<T: Clone> Slot<T> {
    pub(crate) const fn new() -> Slot<T> {
        Slot(Mutex::new(None))
    }

    pub(crate) fn get(&self) -> Option<T> {
        self.0.lock().unwrap().clone()
    }

    pub(crate) fn set(&self, value: Option<T>) {
        *self.0.lock().unwrap() = value;
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.0.lock().unwrap().take()
    }
}
