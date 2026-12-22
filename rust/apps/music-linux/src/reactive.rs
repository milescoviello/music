use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

type Listener<T> = Box<dyn Fn(&T) -> bool>;

thread_local! {
    static RELEASES: RefCell<HashMap<usize, Vec<Rc<Cell<bool>>>>> = RefCell::new(HashMap::new());
}

fn release_flag(widget: &gtk::Widget) -> Rc<Cell<bool>> {
    let flag = Rc::new(Cell::new(false));
    let key = widget.as_ptr() as usize;
    let first = RELEASES.with(|releases| {
        let mut releases = releases.borrow_mut();
        let first = !releases.contains_key(&key);
        releases.entry(key).or_default().push(flag.clone());
        first
    });
    if first {
        widget.add_weak_ref_notify_local(move || {
            RELEASES.with(|releases| releases.borrow_mut().remove(&key));
        });
    }
    flag
}

pub fn release(widget: &gtk::Widget) {
    let mut pending = vec![widget.clone()];
    while let Some(w) = pending.pop() {
        if let Some(flags) = RELEASES.with(|releases| releases.borrow_mut().remove(&(w.as_ptr() as usize))) {
            flags.iter().for_each(|flag| flag.set(true));
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            pending.push(c);
        }
    }
}

pub struct Observable<T> {
    value: Rc<RefCell<T>>,
    listeners: Rc<RefCell<Vec<Listener<T>>>>,
}

impl<T> Clone for Observable<T> {
    fn clone(&self) -> Self {
        Observable {
            value: self.value.clone(),
            listeners: self.listeners.clone(),
        }
    }
}

impl<T: Clone + PartialEq + 'static> Observable<T> {
    pub fn new(value: T) -> Self {
        Observable {
            value: Rc::new(RefCell::new(value)),
            listeners: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub fn get(&self) -> T {
        self.value.borrow().clone()
    }

    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.value.borrow())
    }

    pub fn set(&self, value: T) {
        if *self.value.borrow() == value {
            return;
        }
        *self.value.borrow_mut() = value;
        self.notify();
    }

    pub fn update(&self, f: impl FnOnce(&mut T)) {
        f(&mut self.value.borrow_mut());
        self.notify();
    }

    fn notify(&self) {
        let value = self.value.borrow().clone();
        // A watcher may add watchers; taken out while running, put back after.
        let listeners = std::mem::take(&mut *self.listeners.borrow_mut());
        let kept: Vec<Listener<T>> = listeners.into_iter().filter(|l| l(&value)).collect();
        let mut current = self.listeners.borrow_mut();
        let added = std::mem::take(&mut *current);
        *current = kept;
        current.extend(added);
    }

    pub fn observe(&self, f: impl Fn(&T) -> bool + 'static) {
        let keep = f(&self.value.borrow());
        if keep {
            self.listeners.borrow_mut().push(Box::new(f));
        }
    }

    pub fn watch<W: IsA<glib::Object>>(&self, widget: &W, f: impl Fn(&W, &T) + 'static) {
        let weak = widget.downgrade();
        let f = Rc::new(f);
        let missed = Rc::new(Cell::new(false));
        let mut released = Rc::new(Cell::new(false));
        f(widget, &self.value.borrow());
        if let Some(shown) = widget.dynamic_cast_ref::<gtk::Widget>() {
            released = release_flag(shown);
            let (weak, held, missed, me) = (weak.clone(), Rc::downgrade(&f), missed.clone(), self.clone());
            shown.connect_notify_local(Some("root"), move |shown, _| {
                if shown.root().is_some()
                    && missed.replace(false)
                    && let (Some(w), Some(f)) = (weak.upgrade(), held.upgrade())
                {
                    me.with(|value| f(&w, value));
                }
            });
        }
        self.listeners
            .borrow_mut()
            .push(Box::new(move |value| match weak.upgrade() {
                Some(_) if released.get() => false,
                Some(w) => {
                    if w.dynamic_cast_ref::<gtk::Widget>().is_some_and(|w| w.root().is_none()) {
                        missed.set(true);
                    } else {
                        f(&w, value);
                    }
                    true
                }
                None => false,
            }));
    }

    pub fn sender(&self) -> async_channel::Sender<T> {
        let (tx, rx) = async_channel::unbounded::<T>();
        let me = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(value) = rx.recv().await {
                // Only the newest of a burst matters.
                let mut latest = value;
                while let Ok(newer) = rx.try_recv() {
                    latest = newer;
                }
                me.set(latest);
            }
        });
        tx
    }
}

pub fn watch2<W: IsA<glib::Object>, A: Clone + PartialEq + 'static, B: Clone + PartialEq + 'static>(
    widget: &W,
    a: &Observable<A>,
    b: &Observable<B>,
    f: impl Fn(&W, &A, &B) + 'static,
) {
    let f = Rc::new(f);
    let (b1, f1) = (b.clone(), f.clone());
    a.watch(widget, move |w, av| b1.with(|bv| f1(w, av, bv)));
    let (a2, f2) = (a.clone(), f);
    b.watch(widget, move |w, bv| a2.with(|av| f2(w, av, bv)));
}

pub fn keep<W: IsA<gtk::Widget>, T: 'static>(widget: &W, value: T) {
    let holder: Rc<RefCell<Option<T>>> = Rc::new(RefCell::new(Some(value)));
    widget.connect_destroy(move |_| {
        holder.borrow_mut().take();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_widget_out_of_every_window_waits_and_catches_up_when_shown() {
        crate::test_gtk::on_gtk(|| {
            let value = Observable::new(0);
            let label = gtk::Label::new(None);
            let seen = Rc::new(RefCell::new(Vec::new()));
            let s = seen.clone();
            value.watch(&label, move |_, v| s.borrow_mut().push(*v));
            value.set(1);
            assert_eq!(*seen.borrow(), [0]);
            let window = gtk::Window::new();
            window.set_child(Some(&label));
            assert_eq!(*seen.borrow(), [0, 1]);
            value.set(2);
            assert_eq!(*seen.borrow(), [0, 1, 2]);
            window.set_child(None::<&gtk::Widget>);
            value.set(3);
            assert_eq!(*seen.borrow(), [0, 1, 2]);
            window.destroy();
        });
    }

    #[test]
    fn a_widget_nothing_else_holds_is_freed_and_forgotten() {
        crate::test_gtk::on_gtk(|| {
            let value = Observable::new(0);
            let weak = {
                let label = gtk::Label::new(None);
                value.watch(&label, |_, _| {});
                label.downgrade()
            };
            value.set(1);
            assert!(weak.upgrade().is_none());
            assert!(value.listeners.borrow().is_empty());
        });
    }

    #[test]
    fn a_released_page_held_by_its_own_watcher_is_freed() {
        crate::test_gtk::on_gtk(|| {
            let value = Observable::new(0);
            let weak = {
                let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let label = gtk::Label::new(None);
                page.append(&label);
                let held = page.clone();
                value.watch(&label, move |_, _| held.set_visible(true));
                release(page.upcast_ref());
                page.downgrade()
            };
            value.set(1);
            assert!(weak.upgrade().is_none());
            assert!(value.listeners.borrow().is_empty());
        });
    }
}
