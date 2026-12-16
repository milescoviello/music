//! What each row of a list does when it is clicked or chosen with Enter. Both reach the
//! list's `row-activated`, so each row's action runs from there, once. A row's `activate`
//! must not be emitted from `row-activated`: a plain row's activation asks its list to
//! activate it, which emits `row-activated` again, round and round until the stack runs out
//! (a click on a song froze the app, then it vanished).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4 as gtk;

#[derive(Clone)]
pub struct RowActions(Rc<RefCell<HashMap<gtk::ListBoxRow, Rc<dyn Fn()>>>>);

impl RowActions {
    /// Runs each row's action when `list` activates the row.
    pub fn on(list: &gtk::ListBox) -> RowActions {
        let actions = RowActions(Rc::default());
        let held = actions.0.clone();
        list.connect_row_activated(move |_, row| {
            let action = held.borrow().get(row).cloned();
            if let Some(action) = action {
                action();
            }
        });
        actions
    }

    pub fn add(&self, row: &gtk::ListBoxRow, action: impl Fn() + 'static) {
        self.0.borrow_mut().insert(row.clone(), Rc::new(action));
    }

    /// Forgets every row's action: for a list whose rows are made again.
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gtk4::prelude::*;

    use super::*;

    #[test]
    fn a_click_or_enter_runs_a_rows_action_once() {
        gtk::init().expect("GTK needs a display: run the tests under xvfb-run");
        let list = gtk::ListBox::new();
        let actions = RowActions::on(&list);
        let (first, second) = (gtk::ListBoxRow::new(), gtk::ListBoxRow::new());
        list.append(&first);
        list.append(&second);
        let runs = Rc::new(Cell::new((0, 0)));
        let counted = runs.clone();
        actions.add(&first, move || counted.set((counted.get().0 + 1, counted.get().1)));
        let counted = runs.clone();
        actions.add(&second, move || counted.set((counted.get().0, counted.get().1 + 1)));
        // Enter: the row's own activation, which asks the list to activate it.
        first.emit_activate();
        assert_eq!(runs.get(), (1, 0));
        // A click: the list activates the row.
        list.emit_by_name::<()>("row-activated", &[&second]);
        assert_eq!(runs.get(), (1, 1));
    }
}
