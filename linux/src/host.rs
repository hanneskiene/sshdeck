//! One Host block from ~/.ssh/config, its sidebar row, and the live state of its session.

use std::cell::{Cell, RefCell};

use gtk::prelude::*;

use crate::ssh_config::HostInfo;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Connecting,
    Connected,
    Exited,
}

pub struct Host {
    pub alias: String,
    info: RefCell<HostInfo>,
    state: Cell<State>,
    pub row: gtk::ListBoxRow,
    dot: gtk::Box,
    subtitle: gtk::Label,
}

impl Host {
    pub fn new(info: HostInfo) -> Host {
        let dot = gtk::Box::builder()
            .css_classes(["dot"])
            .valign(gtk::Align::Start)
            .halign(gtk::Align::Start)
            .margin_top(6)
            .margin_end(11)
            .width_request(7)
            .height_request(7)
            .build();

        let title = gtk::Label::builder()
            .label(&info.alias)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .css_classes(["alias"])
            .build();
        let subtitle = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .css_classes(["subtitle"])
            .build();

        let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
        text.set_hexpand(true);
        text.append(&title);
        text.append(&subtitle);

        let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.append(&dot);
        content.append(&text);

        let row = gtk::ListBoxRow::builder().child(&content).css_classes(["host"]).build();
        row.set_tooltip_text(Some(&info.alias));

        let host = Host {
            alias: info.alias.clone(),
            info: RefCell::new(info.clone()),
            state: Cell::new(State::Idle),
            row,
            dot,
            subtitle,
        };
        host.set_info(info);
        host
    }

    pub fn set_info(&self, info: HostInfo) {
        *self.info.borrow_mut() = info;
        self.subtitle.set_label(&self.subtitle());
    }

    /// user@hostname:port, omitting whatever the config doesn't specify.
    pub fn subtitle(&self) -> String {
        let info = self.info.borrow();
        let host = info.host_name.as_deref().filter(|h| !h.is_empty()).unwrap_or(&self.alias);
        let mut s = match info.user.as_deref().filter(|u| !u.is_empty()) {
            Some(u) => format!("{u}@{host}"),
            None => host.to_string(),
        };
        if let Some(p) = info.port.as_deref().filter(|p| !p.is_empty() && *p != "22") {
            s.push(':');
            s.push_str(p);
        }
        s
    }

    pub fn matches(&self, filter: &str) -> bool {
        let f = filter.trim().to_lowercase();
        f.is_empty() || self.alias.to_lowercase().contains(&f) || self.subtitle().to_lowercase().contains(&f)
    }

    pub fn state(&self) -> State {
        self.state.get()
    }

    pub fn set_state(&self, state: State) {
        if self.state.replace(state) == state {
            return;
        }
        for class in ["connecting", "connected", "exited"] {
            self.dot.remove_css_class(class);
        }
        match state {
            State::Idle => {}
            State::Connecting => self.dot.add_css_class("connecting"),
            State::Connected => self.dot.add_css_class("connected"),
            State::Exited => self.dot.add_css_class("exited"),
        }
    }
}
