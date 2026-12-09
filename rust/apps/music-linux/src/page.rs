//! A page: a header bar over its content, a large title that hands over to the header's small
//! one as it scrolls away, the content clamped to a readable width. (Swift: `Page.make`,
//! `Loader`.)

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

pub struct Page {
    pub page: adw::NavigationPage,
    pub header: adw::HeaderBar,
    pub scroller: Option<gtk::ScrolledWindow>,
}

pub struct PageOptions {
    pub scrolls: bool,
    pub clamp: Option<i32>,
    pub heading: bool,
    pub tag: Option<String>,
}

impl Default for PageOptions {
    fn default() -> Self {
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: true,
            tag: None,
        }
    }
}

pub fn make(title: &str, content: &impl IsA<gtk::Widget>, options: PageOptions) -> Page {
    let bar = adw::HeaderBar::new();
    let mut body: gtk::Widget = content.clone().upcast();
    let large = (options.heading && options.scrolls).then(|| {
        let label = gtk::Label::new(Some(title));
        label.add_css_class("page-heading");
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_margin_top(4);
        label.set_margin_bottom(14);
        label.set_margin_start(12);
        label.set_margin_end(12);
        label
    });
    if let Some(large) = &large {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(large);
        column.append(&body);
        body = column.upcast();
    }
    if let Some(maximum) = options.clamp {
        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(maximum);
        clamp.set_tightening_threshold(maximum.min(700));
        clamp.set_child(Some(&body));
        body = clamp.upcast();
    }
    let mut scroller = None;
    if options.scrolls {
        let window = gtk::ScrolledWindow::new();
        window.set_child(Some(&body));
        window.set_vexpand(true);
        body = window.clone().upcast();
        scroller = Some(window);
    }
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&bar);
    toolbar.set_content(Some(&body));
    let page = adw::NavigationPage::new(&toolbar, title);
    if let Some(tag) = &options.tag {
        page.set_tag(Some(tag));
    }
    if let (Some(_), Some(window)) = (&large, &scroller) {
        let small = adw::WindowTitle::new(title, "");
        small.set_opacity(0.0);
        bar.set_title_widget(Some(&small));
        let adjustment = window.vadjustment();
        adjustment.connect_value_changed(move |a| {
            small.set_opacity(if a.value() > 48.0 { 1.0 } else { 0.0 });
        });
    }
    Page {
        page,
        header: bar,
        scroller,
    }
}

/// A spinner until something loads, then what was built from it -- or the offline page.
pub struct Loader {
    pub bin: adw::Bin,
}

impl Loader {
    pub fn new() -> Self {
        let bin = adw::Bin::new();
        let spinner = adw::Spinner::new();
        spinner.set_size_request(32, 32);
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_margin_top(48);
        spinner.set_margin_bottom(48);
        bin.set_child(Some(&spinner));
        Loader { bin }
    }

    pub fn show(&self, widget: &impl IsA<gtk::Widget>) {
        self.bin.set_child(Some(widget));
    }

    pub fn offline() -> gtk::Widget {
        status(
            "network-offline-symbolic",
            "Couldn't Load",
            Some("The server didn't answer. Downloaded music still plays."),
        )
    }
}

pub fn status(icon: &str, title: &str, description: Option<&str>) -> gtk::Widget {
    let page = adw::StatusPage::new();
    page.set_icon_name(Some(icon));
    page.set_title(title);
    if let Some(d) = description {
        page.set_description(Some(d));
    }
    page.upcast()
}
