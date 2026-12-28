use std::sync::Mutex;

/// Hands out copies only. A guard in an `if let` lives as long as its body, and a call made there that needed
/// the same lock waited for itself for ever, on the phone's main thread.
pub struct Slot<T>(Mutex<Option<T>>);

impl<T: Clone> Default for Slot<T> {
    fn default() -> Slot<T> {
        Slot::new()
    }
}

impl<T: Clone> Slot<T> {
    pub const fn new() -> Slot<T> {
        Slot(Mutex::new(None))
    }

    pub fn get(&self) -> Option<T> {
        self.0.lock().unwrap().clone()
    }

    pub fn set(&self, value: Option<T>) {
        *self.0.lock().unwrap() = value;
    }

    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap().take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_hook_can_take_itself_out_of_the_slot_it_is_called_from() {
        static HOOK: Slot<Arc<dyn Fn() + Send + Sync>> = Slot::new();
        let (done, finished) = std::sync::mpsc::channel();
        HOOK.set(Some(Arc::new(move || {
            HOOK.set(None);
            done.send(()).unwrap();
        })));
        std::thread::spawn(|| {
            if let Some(hook) = HOOK.get() {
                hook();
            }
        });
        finished
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the hook waited for its own lock");
        assert!(HOOK.get().is_none());
    }
}
