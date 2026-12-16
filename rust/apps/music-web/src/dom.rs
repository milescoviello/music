//! Building the page: elements made with a few chained calls. Clicks are not bound per element:
//! an element names what it does in `data-act` (and `data-arg`), and one listener on the document
//! acts on it (`lib.rs`), so pages can be built again and again without leaving listeners behind.

use wasm_bindgen::JsCast;
use web_sys::{Document, Element, HtmlElement};

pub fn document() -> Document {
    web_sys::window().and_then(|w| w.document()).expect("the page has a document")
}

/// An element under construction.
pub struct El(pub Element);

pub fn el(tag: &str) -> El {
    El(document().create_element(tag).expect("a known tag"))
}

/// An element of a class.
pub fn div(class: &str) -> El {
    el("div").class(class)
}

impl El {
    pub fn class(self, class: &str) -> El {
        if !class.is_empty() {
            for name in class.split_whitespace() {
                let _ = self.0.class_list().add_1(name);
            }
        }
        self
    }

    pub fn text(self, text: &str) -> El {
        self.0.set_text_content(Some(text));
        self
    }

    pub fn attr(self, name: &str, value: &str) -> El {
        let _ = self.0.set_attribute(name, value);
        self
    }

    /// What a click on it does, and with what.
    pub fn act(self, action: &str, argument: &str) -> El {
        self.attr("data-act", action).attr("data-arg", argument)
    }

    pub fn child(self, child: El) -> El {
        let _ = self.0.append_child(&child.0);
        self
    }

    pub fn children(self, children: impl IntoIterator<Item = El>) -> El {
        for child in children {
            let _ = self.0.append_child(&child.0);
        }
        self
    }

    /// A child only when there is one.
    pub fn maybe(self, child: Option<El>) -> El {
        match child {
            Some(child) => self.child(child),
            None => self,
        }
    }

    pub fn html(&self) -> &HtmlElement {
        self.0.unchecked_ref()
    }
}

/// An icon, drawn in the text colour (`icons.rs`).
pub fn icon(name: &str) -> El {
    let span = el("span").class("icon");
    span.0.set_inner_html(&crate::icons::svg(name));
    span
}

/// The element with this id, which the shell made.
pub fn by_id(id: &str) -> Element {
    document().get_element_by_id(id).expect("the shell's elements are there")
}

/// Puts the children in place of whatever the element held.
pub fn replace(target: &Element, children: impl IntoIterator<Item = El>) {
    target.set_inner_html("");
    for child in children {
        let _ = target.append_child(&child.0);
    }
}

/// A time as minutes and seconds (hours when there are any).
pub fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, rest) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{rest:02}") } else { format!("{minutes}:{rest:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3725.0), "1:02:05");
    }
}
