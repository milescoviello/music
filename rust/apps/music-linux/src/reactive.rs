//! Values the screens watch. (Swift: `@Observable` and the `observe { }` blocks of the GTK
//! layer, which re-ran whenever a property they read changed.)
//!
//! Here a value is an [`Observable`]; a widget watches it with [`Observable::watch`], which
//! runs at once and again on every change, and stops by itself once the widget is gone.
//! Everything here lives on the GTK main thread; other threads hand values in through
//! [`Observable::sender`].

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

type Listener<T> = Box<dyn Fn(&T) -> bool>;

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

    /// Sets it, telling every watcher -- only when it changed.
    pub fn set(&self, value: T) {
        if *self.value.borrow() == value {
            return;
        }
        *self.value.borrow_mut() = value;
        self.notify();
    }

    /// Changes it in place, then tells every watcher.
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

    /// Runs `f` now and on every change, for as long as `f` returns true.
    pub fn observe(&self, f: impl Fn(&T) -> bool + 'static) {
        let keep = f(&self.value.borrow());
        if keep {
            self.listeners.borrow_mut().push(Box::new(f));
        }
    }

    /// Runs `f` with the widget now and on every change, until the widget is gone.
    pub fn watch<W: IsA<glib::Object>>(&self, widget: &W, f: impl Fn(&W, &T) + 'static) {
        let weak = widget.downgrade();
        self.observe(move |value| match weak.upgrade() {
            Some(w) => {
                f(&w, value);
                true
            }
            None => false,
        });
    }

    /// A way in from other threads: values sent there are set here, on the main loop.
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

/// Two observables together: `f` runs when either changes.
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

/// Keeps `value` alive as long as `widget` lives (a page's state, its loaders).
pub fn keep<W: IsA<gtk::Widget>, T: 'static>(widget: &W, value: T) {
    let holder: Rc<RefCell<Option<T>>> = Rc::new(RefCell::new(Some(value)));
    widget.connect_destroy(move |_| {
        holder.borrow_mut().take();
    });
}
