//! A long list or grid that builds rows only for what is on screen: albums, tracks, artists.
//! (Swift: `ItemList`.) Items stay plain Rust values; the model holds only their indices.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;

pub enum Layout {
    List,
    Grid { min_columns: u32, max_columns: u32 },
}

pub struct ItemList<T: Clone + 'static> {
    pub view: gtk::Widget,
    items: Rc<RefCell<Vec<T>>>,
    strings: gtk::StringList,
    is_grid: bool,
}

impl<T: Clone + 'static> Clone for ItemList<T> {
    fn clone(&self) -> Self {
        ItemList {
            view: self.view.clone(),
            items: self.items.clone(),
            strings: self.strings.clone(),
            is_grid: self.is_grid,
        }
    }
}

impl<T: Clone + 'static> ItemList<T> {
    /// `setup` makes a row and its cell (whatever `bind` needs to fill it); `bind` fills a
    /// row for an item; `activate` is a click or Enter on one.
    pub fn new<C: 'static>(
        layout: Layout,
        setup: impl Fn() -> (gtk::Widget, C) + 'static,
        bind: impl Fn(&C, &T, usize) + 'static,
        activate: Option<Box<dyn Fn(&T, usize, &[T])>>,
    ) -> ItemList<T> {
        let strings = gtk::StringList::new(&[]);
        let selection = gtk::NoSelection::new(Some(strings.clone()));
        let factory = gtk::SignalListItemFactory::new();
        let items: Rc<RefCell<Vec<T>>> = Rc::new(RefCell::new(Vec::new()));
        let cells: Rc<RefCell<Vec<(gtk::Widget, Rc<C>)>>> = Rc::new(RefCell::new(Vec::new()));
        let c = cells.clone();
        factory.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let (widget, cell) = setup();
            item.set_child(Some(&widget));
            c.borrow_mut().push((widget, Rc::new(cell)));
        });
        let (c, i) = (cells.clone(), items.clone());
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(child) = item.child() else { return };
            let Some(index) = item
                .item()
                .and_then(|o| o.downcast::<gtk::StringObject>().ok())
                .and_then(|s| s.string().parse::<usize>().ok())
            else {
                return;
            };
            let cell = c
                .borrow()
                .iter()
                .find(|(w, _)| *w == child)
                .map(|(_, cell)| cell.clone());
            let Some(cell) = cell else { return };
            let value = i.borrow().get(index).cloned();
            if let Some(value) = value {
                bind(&cell, &value, index);
            }
        });
        let c = cells.clone();
        factory.connect_teardown(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let Some(child) = item.child() {
                c.borrow_mut().retain(|(w, _)| *w != child);
            }
        });
        let (view, is_grid): (gtk::Widget, bool) = match layout {
            Layout::List => {
                let v = gtk::ListView::new(Some(selection), Some(factory));
                v.set_single_click_activate(true);
                if let Some(a) = activate {
                    let i = items.clone();
                    v.connect_activate(move |_, position| {
                        let list = i.borrow().clone();
                        if let Some(item) = list.get(position as usize) {
                            a(item, position as usize, &list);
                        }
                    });
                }
                (v.upcast(), false)
            }
            Layout::Grid {
                min_columns,
                max_columns,
            } => {
                let v = gtk::GridView::new(Some(selection), Some(factory));
                v.set_min_columns(min_columns);
                v.set_max_columns(max_columns);
                v.set_single_click_activate(true);
                if let Some(a) = activate {
                    let i = items.clone();
                    v.connect_activate(move |_, position| {
                        let list = i.borrow().clone();
                        if let Some(item) = list.get(position as usize) {
                            a(item, position as usize, &list);
                        }
                    });
                }
                (v.upcast(), true)
            }
        };
        ItemList {
            view,
            items,
            strings,
            is_grid,
        }
    }

    pub fn items(&self) -> Vec<T> {
        self.items.borrow().clone()
    }

    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }

    pub fn set(&self, items: Vec<T>) {
        let previous = self.strings.n_items();
        let indices: Vec<String> = (0..items.len()).map(|i| i.to_string()).collect();
        *self.items.borrow_mut() = items;
        let refs: Vec<&str> = indices.iter().map(String::as_str).collect();
        self.strings.splice(0, previous, &refs);
    }

    pub fn scroll_to(&self, index: usize) {
        if index >= self.len() {
            return;
        }
        if self.is_grid {
            if let Some(g) = self.view.downcast_ref::<gtk::GridView>() {
                g.scroll_to(index as u32, gtk::ListScrollFlags::NONE, None);
            }
        } else if let Some(l) = self.view.downcast_ref::<gtk::ListView>() {
            l.scroll_to(index as u32, gtk::ListScrollFlags::NONE, None);
        }
    }
}

/// Runs `f` as the scroller nears its end (within `margin` pixels): the next page.
pub fn on_near_end(scroller: &gtk::ScrolledWindow, margin: f64, f: impl Fn() + 'static) {
    scroller.vadjustment().connect_value_changed(move |a| {
        let (value, upper, page) = (a.value(), a.upper(), a.page_size());
        if upper > page && value + page >= upper - margin {
            f();
        }
    });
}
