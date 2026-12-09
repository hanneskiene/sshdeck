//! The main window: host sidebar on the left, one terminal per live session on the right.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::host::{Host, State};
use crate::session::Session;
use crate::ssh_config::{self, Paths};

const APP_TITLE: &str = "SSH Deck";
const CONFIG_TEMPLATE: &str = "# Each Host entry appears in SSH Deck's sidebar.\n\
#\n\
# Host example\n\
#     HostName example.com\n\
#     User me\n\
#     Port 22\n\
#     IdentityFile ~/.ssh/id_ed25519\n";

pub struct Deck {
    paths: Paths,
    pub window: gtk::ApplicationWindow,

    hosts: RefCell<Vec<Rc<Host>>>,
    sessions: RefCell<Vec<Rc<Session>>>,
    /// The host whose session (or exited bar) is on screen; None shows the placeholder.
    active: RefCell<Option<Rc<Host>>>,

    list: gtk::ListBox,
    filter: gtk::Text,
    filter_kbd: gtk::Label,
    count: gtk::Label,
    no_match: gtk::Label,
    stack: gtk::Stack,
    placeholder: gtk::Widget,
    empty: gtk::Widget,
    exited_bar: gtk::Revealer,
    exited_host: gtk::Label,
    reconnect: gtk::Button,

    monitors: RefCell<Vec<gio::FileMonitor>>,
    watched: RefCell<BTreeSet<PathBuf>>,
    debounce: RefCell<Option<glib::SourceId>>,
}

impl Deck {
    pub fn new(app: &gtk::Application) -> Rc<Deck> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(APP_TITLE)
            .default_width(1180)
            .default_height(720)
            .icon_name("sshdeck")
            .build();
        window.set_size_request(640, 380);

        // ───────────── Sidebar ─────────────
        let section = label("HOSTS", &["section"]);
        section.set_hexpand(true);
        section.set_xalign(0.0);
        let count = label("", &["count"]);
        let heading = hbox(&[section.upcast_ref(), count.upcast_ref()]);
        heading.set_margin_start(2);
        heading.set_margin_end(2);
        heading.set_margin_bottom(10);

        let filter = gtk::Text::builder().placeholder_text("Filter").hexpand(true).width_chars(1).build();
        let filter_kbd = label("Ctrl K", &["kbd"]);
        filter_kbd.set_valign(gtk::Align::Center);
        let search_icon = gtk::Image::from_icon_name("system-search-symbolic");
        let filter_box = hbox(&[search_icon.upcast_ref(), filter.upcast_ref(), filter_kbd.upcast_ref()]);
        filter_box.set_spacing(8);
        filter_box.add_css_class("filter");
        {
            let click = gtk::GestureClick::new();
            let filter = filter.clone();
            click.connect_pressed(move |_, _, _, _| {
                filter.grab_focus();
            });
            filter_box.add_controller(click);
        }

        let header = vbox(&[heading.upcast_ref(), filter_box.upcast_ref()]);
        header.set_margin_start(14);
        header.set_margin_end(14);
        header.set_margin_top(12);
        header.set_margin_bottom(8);

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .activate_on_single_click(true)
            .css_classes(["hosts"])
            .build();
        let list_scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .margin_start(8)
            .margin_end(6)
            .build();
        let no_match = label("No matching hosts", &["hint"]);
        no_match.set_valign(gtk::Align::Start);
        no_match.set_margin_top(18);
        no_match.set_visible(false);
        no_match.set_can_target(false);
        let list_overlay = gtk::Overlay::builder().child(&list_scroll).vexpand(true).build();
        list_overlay.add_overlay(&no_match);

        let edit_btn = gtk::Button::builder()
            .child(&icon_label("document-edit-symbolic", "Edit config"))
            .tooltip_text("Open ~/.ssh/config")
            .css_classes(["ghost"])
            .build();
        let reload_btn = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text("Reload hosts")
            .css_classes(["ghost"])
            .build();
        let footer = hbox(&[edit_btn.upcast_ref(), reload_btn.upcast_ref()]);
        footer.add_css_class("footer");

        let sidebar = vbox(&[header.upcast_ref(), list_overlay.upcast_ref(), footer.upcast_ref()]);
        sidebar.add_css_class("sidebar");
        sidebar.set_size_request(240, -1);
        sidebar.set_hexpand(false); // stop the filter's hexpand from propagating up

        let divider = gtk::Box::builder().css_classes(["divider"]).build();

        // ───────────── Content ─────────────
        let placeholder = centered(&[
            big_icon("utilities-terminal-symbolic").upcast(),
            spaced(label("Select a host to connect", &["placeholder-title"]), 14),
            spaced(label("Ctrl+Tab or Ctrl+PgDn switches between open sessions", &["hint"]), 4),
        ]);

        let body = gtk::Label::builder()
            .use_markup(true)
            .label(
                "Add <span font_family=\"monospace\" foreground=\"#E4E4E8\">Host</span> entries to ~/.ssh/config.\n\
                 The list updates as soon as you save.",
            )
            .justify(gtk::Justification::Center)
            .css_classes(["empty-body"])
            .build();
        let open_cfg_btn = gtk::Button::builder()
            .label("Open ssh config")
            .css_classes(["filled"])
            .halign(gtk::Align::Center)
            .margin_top(18)
            .build();
        let empty = centered(&[
            big_icon("utilities-terminal-symbolic").upcast(),
            spaced(label("No hosts yet", &["empty-title"]), 14),
            spaced(body, 6),
            open_cfg_btn.clone().upcast(),
        ]);

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .vexpand(true)
            .hexpand(true)
            .build();
        stack.add_named(&placeholder, Some("placeholder"));
        stack.add_named(&empty, Some("empty"));

        // Shown under a session whose ssh process ended.
        let exited_dot = gtk::Box::builder().css_classes(["dot", "exited"]).valign(gtk::Align::Center).build();
        let ended = label("Session ended", &["ended"]);
        ended.set_margin_start(10);
        let exited_host = label("", &["muted"]);
        exited_host.set_margin_start(8);
        exited_host.set_hexpand(true);
        exited_host.set_xalign(0.0);
        let reconnect_content = hbox(&[label("Reconnect", &[]).upcast_ref(), label("Enter", &["muted"]).upcast_ref()]);
        reconnect_content.set_spacing(10);
        let reconnect = gtk::Button::builder()
            .child(&reconnect_content)
            .css_classes(["filled", "small"])
            .valign(gtk::Align::Center)
            .build();
        let bar = hbox(&[exited_dot.upcast_ref(), ended.upcast_ref(), exited_host.upcast_ref(), reconnect.upcast_ref()]);
        bar.add_css_class("exited-bar");
        let exited_bar = gtk::Revealer::builder()
            .child(&bar)
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .transition_duration(140)
            .build();

        let content = vbox(&[stack.upcast_ref(), exited_bar.upcast_ref()]);
        content.add_css_class("content");
        content.set_hexpand(true);

        let root = hbox(&[sidebar.upcast_ref(), divider.upcast_ref(), content.upcast_ref()]);
        window.set_child(Some(&root));

        let deck = Rc::new(Deck {
            paths: Paths::from_env(),
            window,
            hosts: RefCell::default(),
            sessions: RefCell::default(),
            active: RefCell::default(),
            list,
            filter,
            filter_kbd,
            count,
            no_match,
            stack,
            placeholder: placeholder.upcast(),
            empty: empty.upcast(),
            exited_bar,
            exited_host,
            reconnect,
            monitors: RefCell::default(),
            watched: RefCell::default(),
            debounce: RefCell::default(),
        });

        deck.wire(&edit_btn, &reload_btn, &open_cfg_btn);
        deck.reload_hosts();

        let initial_focus: gtk::Widget =
            if deck.hosts.borrow().is_empty() { deck.filter.clone().upcast() } else { deck.list.clone().upcast() };
        initial_focus.grab_focus();
        if let Some(row) = deck.list.row_at_index(0) {
            deck.list.set_focus_child(Some(&row));
        }

        if cfg!(debug_assertions) {
            // Dev aid: SSHDECK_AUTOCONNECT=alias1,alias2 opens sessions at startup.
            if let Ok(auto) = std::env::var("SSHDECK_AUTOCONNECT") {
                for a in auto.split(',') {
                    let h = deck.hosts.borrow().iter().find(|h| h.alias == a).cloned();
                    if let Some(h) = h {
                        deck.connect(&h);
                    }
                }
            }
        }
        deck
    }

    fn wire(self: &Rc<Self>, edit_btn: &gtk::Button, reload_btn: &gtk::Button, open_cfg_btn: &gtk::Button) {
        let weak = Rc::downgrade(self);
        let w = move || weak.clone();

        // Sidebar list
        self.list.set_filter_func({
            let w = w();
            move |row| {
                let Some(d) = w.upgrade() else { return true };
                let text = d.filter.text();
                d.host_for_row(row).is_none_or(|h| h.matches(&text))
            }
        });
        self.list.connect_row_activated({
            let w = w();
            move |_, row| {
                if let Some(d) = w.upgrade() {
                    if let Some(h) = d.host_for_row(row) {
                        d.connect(&h);
                    }
                }
            }
        });
        // Arrowing through the list switches between already-open sessions, but never opens new ones.
        self.list.connect_row_selected({
            let w = w();
            move |_, row| {
                let (Some(d), Some(row)) = (w.upgrade(), row) else { return };
                let Some(h) = d.host_for_row(row) else { return };
                let is_active = d.active.borrow().as_ref().is_some_and(|a| Rc::ptr_eq(a, &h));
                if d.session_for(&h).is_some() && !is_active {
                    *d.active.borrow_mut() = Some(h);
                    d.update_view();
                }
            }
        });
        let menu_click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        menu_click.connect_pressed({
            let w = w();
            move |g, _, x, y| {
                let Some(d) = w.upgrade() else { return };
                let Some(row) = d.list.row_at_y(y as i32) else { return };
                if let Some(h) = d.host_for_row(&row) {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    d.show_host_menu(&h, x, y);
                }
            }
        });
        self.list.add_controller(menu_click);

        // Filter
        self.filter.connect_changed({
            let w = w();
            move |f| {
                let Some(d) = w.upgrade() else { return };
                d.filter_kbd.set_visible(f.text().is_empty());
                d.list.invalidate_filter();
                d.update_view();
            }
        });
        self.filter.connect_activate({
            let w = w();
            move |_| {
                let Some(d) = w.upgrade() else { return };
                let selected = d.list.selected_row().filter(|r| r.is_child_visible()).and_then(|r| d.host_for_row(&r));
                if let Some(h) = selected.or_else(|| d.visible_hosts().into_iter().next()) {
                    d.connect(&h);
                }
            }
        });
        let filter_keys = gtk::EventControllerKey::new();
        filter_keys.connect_key_pressed({
            let w = w();
            move |_, key, _, _| {
                let Some(d) = w.upgrade() else { return glib::Propagation::Proceed };
                match key {
                    gdk::Key::Down => {
                        let target = d
                            .list
                            .selected_row()
                            .filter(|r| r.is_child_visible())
                            .or_else(|| d.visible_hosts().first().map(|h| h.row.clone()));
                        if let Some(row) = target {
                            d.list.select_row(Some(&row));
                            row.grab_focus();
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Escape => {
                        d.filter.set_text("");
                        match d.active_session() {
                            Some(s) => s.focus(),
                            None => {
                                d.list.grab_focus();
                            }
                        }
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            }
        });
        self.filter.add_controller(filter_keys);

        // Buttons
        edit_btn.connect_clicked({
            let w = w();
            move |_| {
                if let Some(d) = w.upgrade() {
                    d.open_config();
                }
            }
        });
        open_cfg_btn.connect_clicked({
            let w = w();
            move |_| {
                if let Some(d) = w.upgrade() {
                    d.open_config();
                }
            }
        });
        reload_btn.connect_clicked({
            let w = w();
            move |_| {
                if let Some(d) = w.upgrade() {
                    d.reload_hosts();
                }
            }
        });
        self.reconnect.connect_clicked({
            let w = w();
            move |_| {
                let Some(d) = w.upgrade() else { return };
                let active = d.active.borrow().clone();
                if let Some(h) = active {
                    d.reconnect(&h);
                }
            }
        });

        // Window-wide shortcuts, captured before the terminal sees them.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed({
            let w = w();
            move |_, key, _, mods| {
                let Some(d) = w.upgrade() else { return glib::Propagation::Proceed };
                d.on_shortcut(key, mods)
            }
        });
        self.window.add_controller(keys);

        self.window.connect_close_request({
            let w = w();
            move |_| {
                if let Some(d) = w.upgrade() {
                    for s in d.sessions.borrow().iter() {
                        s.close();
                    }
                }
                glib::Propagation::Proceed
            }
        });
    }

    fn on_shortcut(self: &Rc<Self>, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        if !ctrl {
            return glib::Propagation::Proceed;
        }
        // While a terminal has focus, only Ctrl+Shift shortcuts and Ctrl+PgUp/PgDn belong to the app;
        // Ctrl+K, Ctrl+Tab etc. go to the shell.
        let in_terminal = self.active_session().is_some_and(|s| s.terminal().has_focus());
        match key.to_lower() {
            gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab if !in_terminal => {
                let back = shift || key == gdk::Key::ISO_Left_Tab;
                self.cycle(if back { -1 } else { 1 });
            }
            gdk::Key::Page_Down | gdk::Key::KP_Page_Down if !shift => self.cycle(1),
            gdk::Key::Page_Up | gdk::Key::KP_Page_Up if !shift => self.cycle(-1),
            gdk::Key::k if shift || !in_terminal => {
                self.filter.grab_focus();
                self.filter.select_region(0, -1);
            }
            gdk::Key::w if shift => {
                let active = self.active.borrow().clone();
                if let Some(h) = active {
                    self.disconnect(&h);
                }
            }
            gdk::Key::c if shift && in_terminal => self.active_session().unwrap().copy(),
            gdk::Key::v if shift && in_terminal => self.active_session().unwrap().paste(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    // ───────────── Hosts ─────────────

    fn reload_hosts(self: &Rc<Self>) {
        let loaded = ssh_config::load(&self.paths);
        let selected = self.list.selected_row().and_then(|r| self.host_for_row(&r));

        let mut previous: Vec<Rc<Host>> = self.hosts.borrow().clone();
        let mut next = Vec::with_capacity(loaded.hosts.len());
        for info in loaded.hosts {
            let pos = previous.iter().position(|h| h.alias == info.alias);
            let host = match pos {
                Some(i) => {
                    let h = previous.swap_remove(i);
                    h.set_info(info);
                    h
                }
                None => Rc::new(Host::new(info)),
            };
            next.push(host);
        }

        // Hosts removed from the config: end their sessions.
        for gone in &previous {
            self.disconnect(gone);
        }

        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }
        *self.hosts.borrow_mut() = next;
        for h in self.hosts.borrow().iter() {
            self.list.append(&h.row);
        }

        if let Some(sel) = selected.filter(|s| self.contains(s)) {
            self.list.select_row(Some(&sel.row));
        }
        let n = self.hosts.borrow().len();
        self.count.set_label(&if n > 0 { n.to_string() } else { String::new() });
        self.update_watcher(loaded.dirs);
        self.update_view();
    }

    fn update_watcher(self: &Rc<Self>, mut dirs: BTreeSet<PathBuf>) {
        dirs.insert(self.paths.ssh_dir.clone());
        dirs.retain(|d| d.is_dir());
        if *self.watched.borrow() == dirs {
            return;
        }
        let mut monitors = Vec::new();
        for dir in &dirs {
            let Ok(m) = gio::File::for_path(dir).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            else {
                continue;
            };
            let weak = Rc::downgrade(self);
            m.connect_changed(move |_, file, other, _| {
                // known_hosts etc. change on every connect; only react to config files.
                let noisy = |f: &gio::File| {
                    f.basename().and_then(|b| b.to_str().map(|s| s.starts_with("known_hosts"))).unwrap_or(false)
                };
                if noisy(file) && other.is_none_or(noisy) {
                    return;
                }
                if let Some(d) = weak.upgrade() {
                    d.schedule_reload();
                }
            });
            monitors.push(m);
        }
        *self.monitors.borrow_mut() = monitors;
        *self.watched.borrow_mut() = dirs;
    }

    fn schedule_reload(self: &Rc<Self>) {
        if let Some(id) = self.debounce.take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(d) = weak.upgrade() {
                d.debounce.take();
                d.reload_hosts();
            }
        });
        *self.debounce.borrow_mut() = Some(id);
    }

    fn host_for_row(&self, row: &gtk::ListBoxRow) -> Option<Rc<Host>> {
        self.hosts.borrow().iter().find(|h| h.row == *row).cloned()
    }

    fn contains(&self, host: &Rc<Host>) -> bool {
        self.hosts.borrow().iter().any(|h| Rc::ptr_eq(h, host))
    }

    fn visible_hosts(&self) -> Vec<Rc<Host>> {
        let text = self.filter.text();
        self.hosts.borrow().iter().filter(|h| h.matches(&text)).cloned().collect()
    }

    // ───────────── Sessions ─────────────

    fn session_for(&self, host: &Rc<Host>) -> Option<Rc<Session>> {
        self.sessions.borrow().iter().find(|s| Rc::ptr_eq(&s.host, host)).cloned()
    }

    fn active_session(&self) -> Option<Rc<Session>> {
        self.active.borrow().as_ref().and_then(|h| self.session_for(h))
    }

    /// Show a host's session, starting one if needed (or restarting if it ended).
    fn connect(self: &Rc<Self>, host: &Rc<Host>) {
        let session = match self.session_for(host) {
            Some(_) if host.state() == State::Exited => return self.reconnect(host),
            Some(s) => s,
            None => {
                let weak = Rc::downgrade(self);
                let s = Session::new(host.clone(), self.paths.override_path.clone(), move || {
                    if let Some(d) = weak.upgrade() {
                        d.update_view();
                    }
                });
                self.stack.add_child(&s.page);
                self.sessions.borrow_mut().push(s.clone());
                s
            }
        };

        *self.active.borrow_mut() = Some(host.clone());
        if self.list.selected_row().as_ref() != Some(&host.row) {
            self.list.select_row(Some(&host.row));
        }
        self.update_view();
        focus_later(&session);
    }

    fn reconnect(self: &Rc<Self>, host: &Rc<Host>) {
        let Some(session) = self.session_for(host) else { return self.connect(host) };
        session.restart();
        *self.active.borrow_mut() = Some(host.clone());
        self.update_view();
        focus_later(&session);
    }

    fn disconnect(self: &Rc<Self>, host: &Rc<Host>) {
        let session = {
            let mut sessions = self.sessions.borrow_mut();
            let Some(i) = sessions.iter().position(|s| Rc::ptr_eq(&s.host, host)) else { return };
            sessions.remove(i)
        };
        session.close();
        self.stack.remove(&session.page);
        self.update_view();
    }

    /// Single place that decides what the content pane shows.
    fn update_view(&self) {
        let has_hosts = !self.hosts.borrow().is_empty();
        let stale = self.active.borrow().as_ref().is_some_and(|a| !self.contains(a));
        if stale {
            *self.active.borrow_mut() = None;
        }
        let active = self.active.borrow().clone();
        let session = self.active_session();
        let exited = session.is_some() && active.as_ref().is_some_and(|h| h.state() == State::Exited);

        let page: &gtk::Widget = match &session {
            _ if !has_hosts => &self.empty,
            Some(s) => s.page.upcast_ref(),
            None => &self.placeholder,
        };
        if self.stack.visible_child().as_ref() != Some(page) {
            self.stack.set_visible_child(page);
        }

        self.exited_bar.set_reveal_child(exited);
        self.no_match.set_visible(has_hosts && self.visible_hosts().is_empty());

        if let (true, Some(h)) = (exited, &active) {
            self.exited_host.set_label(&h.alias);
            // Pull focus out of the dead terminal so Enter hits Reconnect (but leave the sidebar alone).
            let in_sidebar = self.filter.has_focus() || self.list.focus_child().is_some_and(|c| c.has_focus());
            if !in_sidebar {
                let btn = self.reconnect.clone();
                glib::idle_add_local_once(move || {
                    btn.grab_focus();
                });
            }
        }

        let title = match (&session, &active) {
            (Some(_), Some(h)) => format!("{} — {APP_TITLE}", h.alias),
            _ => APP_TITLE.to_string(),
        };
        self.window.set_title(Some(&title));
    }

    /// Cycle through hosts with an open session, in sidebar order (Ctrl+Tab).
    fn cycle(self: &Rc<Self>, dir: i32) {
        let open: Vec<Rc<Host>> =
            self.hosts.borrow().iter().filter(|h| self.session_for(h).is_some()).cloned().collect();
        if open.is_empty() {
            return;
        }
        let n = open.len() as i32;
        let i = self
            .active
            .borrow()
            .as_ref()
            .and_then(|a| open.iter().position(|h| Rc::ptr_eq(h, a)))
            .map_or(-1, |i| i as i32);
        let next = open[((i + dir) % n + n) as usize % n as usize].clone();
        if next.state() == State::Exited {
            *self.active.borrow_mut() = Some(next.clone());
            self.list.select_row(Some(&next.row));
            self.update_view();
        } else {
            self.connect(&next);
        }
    }

    /// Per-host context menu, built on demand for the row under the cursor.
    fn show_host_menu(self: &Rc<Self>, host: &Rc<Host>, x: f64, y: f64) {
        let open = self.session_for(host).is_some();
        let actions = gio::SimpleActionGroup::new();
        let add = |name: &str, enabled: bool, f: fn(&Rc<Deck>, &Rc<Host>)| {
            let a = gio::SimpleAction::new(name, None);
            a.set_enabled(enabled);
            let (weak, host) = (Rc::downgrade(self), host.clone());
            a.connect_activate(move |_, _| {
                if let Some(d) = weak.upgrade() {
                    f(&d, &host);
                }
            });
            actions.add_action(&a);
        };
        add("connect", true, |d, h| d.connect(h));
        add("reconnect", open, |d, h| d.reconnect(h));
        add("disconnect", open, |d, h| d.disconnect(h));

        let menu = gio::Menu::new();
        let connect_label = if open && host.state() != State::Exited { "Show" } else { "Connect" };
        menu.append(Some(connect_label), Some("host.connect"));
        menu.append(Some("Reconnect"), Some("host.reconnect"));
        menu.append(Some("Disconnect"), Some("host.disconnect"));

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.insert_action_group("host", Some(&actions));
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_position(gtk::PositionType::Bottom);
        popover.set_parent(&self.list);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }

    fn open_config(self: &Rc<Self>) {
        let path = self.paths.config.clone();
        let result = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(self.paths.config_dir())?;
            if !path.exists() {
                std::fs::write(&path, CONFIG_TEMPLATE)?;
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.alert("Couldn't open ssh config", &e.to_string());
            return;
        }
        self.reload_hosts();

        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&path)));
        let weak = Rc::downgrade(self);
        launcher.launch(Some(&self.window), gio::Cancellable::NONE, move |res| {
            if let (Err(e), Some(d)) = (res, weak.upgrade()) {
                if !e.matches(gtk::DialogError::Dismissed) {
                    d.alert("Couldn't open ssh config", e.message());
                }
            }
        });
    }

    fn alert(&self, title: &str, detail: &str) {
        gtk::AlertDialog::builder().modal(true).message(title).detail(detail).build().show(Some(&self.window));
    }
}

fn focus_later(session: &Rc<Session>) {
    let weak: Weak<Session> = Rc::downgrade(session);
    glib::idle_add_local_once(move || {
        if let Some(s) = weak.upgrade() {
            s.focus();
        }
    });
}

// ───────────── Small widget helpers ─────────────

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().label(text).css_classes(classes.iter().copied().collect::<Vec<_>>()).build()
}

fn hbox(children: &[&gtk::Widget]) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    for c in children {
        b.append(*c);
    }
    b
}

fn vbox(children: &[&gtk::Widget]) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for c in children {
        b.append(*c);
    }
    b
}

fn centered(children: &[gtk::Widget]) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.set_halign(gtk::Align::Center);
    b.set_valign(gtk::Align::Center);
    b.add_css_class("placeholder");
    for c in children {
        b.append(c);
    }
    b
}

fn spaced(l: gtk::Label, top: i32) -> gtk::Widget {
    l.set_margin_top(top);
    l.upcast()
}

fn big_icon(name: &str) -> gtk::Image {
    let img = gtk::Image::from_icon_name(name);
    img.set_pixel_size(30);
    img.add_css_class("big-icon");
    img
}

fn icon_label(icon: &str, text: &str) -> gtk::Box {
    let img = gtk::Image::from_icon_name(icon);
    let b = hbox(&[img.upcast_ref(), label(text, &[]).upcast_ref()]);
    b.set_spacing(7);
    b
}
