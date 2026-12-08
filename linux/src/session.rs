//! A live ssh process for one host, rendered by an embedded VTE terminal.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use gtk::{gdk, gio, glib, pango};
use vte::prelude::*;

use crate::host::{Host, State};

const FONT: &str = "Cascadia Mono, JetBrains Mono, Adwaita Mono, Source Code Pro, monospace 11";
const PCRE2_MULTILINE: u32 = 0x0000_0400;
const URL_PATTERN: &str = r#"\b(?:https?|ftp)://[^\s<>"'`]*[^\s<>"'`.,;:!?)\]}]"#;

const FOREGROUND: &str = "#D7D7DC";
const BACKGROUND: &str = "#111113";
const SELECTION: &str = "#3A3F5A";
const CURSOR: &str = "#D7D7DC";
/// black, red, green, yellow, blue, magenta, cyan, white, then bright variants
const PALETTE: [&str; 16] = [
    "#1E1E22", "#E06C75", "#98C379", "#E5C07B", "#61AFEF", "#C678DD", "#56B6C2", "#C8C8CE",
    "#5C5C66", "#EF8891", "#B1D99A", "#F0D197", "#82C1F5", "#D69AE8", "#7CCAD4", "#F2F2F5",
];

pub struct Session {
    pub host: Rc<Host>,
    /// The stack page; its single child is swapped on restart.
    pub page: gtk::Box,
    terminal: RefCell<vte::Terminal>,
    pid: Cell<Option<glib::Pid>>,
    /// Ignore exit notifications from a terminal we already replaced.
    generation: Cell<u32>,
    closing: Cell<bool>,
    ssh_config: Option<PathBuf>,
    on_exit: Box<dyn Fn()>,
}

impl Session {
    /// `on_exit` runs when the ssh process ends on its own.
    pub fn new(host: Rc<Host>, ssh_config: Option<PathBuf>, on_exit: impl Fn() + 'static) -> Rc<Session> {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.add_css_class("session");
        let session = Rc::new(Session {
            host,
            page,
            terminal: RefCell::new(vte::Terminal::new()),
            pid: Cell::new(None),
            generation: Cell::new(0),
            closing: Cell::new(false),
            ssh_config,
            on_exit: Box::new(on_exit),
        });
        session.create_terminal();
        session
    }

    pub fn terminal(&self) -> vte::Terminal {
        self.terminal.borrow().clone()
    }

    pub fn focus(&self) {
        self.terminal().grab_focus();
    }

    /// Replaces the terminal with a fresh ssh process.
    pub fn restart(self: &Rc<Self>) {
        self.kill();
        self.create_terminal();
    }

    pub fn close(&self) {
        self.closing.set(true);
        self.generation.set(self.generation.get() + 1);
        self.kill();
        self.host.set_state(State::Idle);
    }

    pub fn copy(&self) {
        let t = self.terminal();
        if t.has_selection() {
            t.copy_clipboard_format(vte::Format::Text);
        }
    }

    pub fn paste(&self) {
        self.terminal().paste_clipboard();
    }

    fn kill(&self) {
        if let Some(pid) = self.pid.take() {
            // SAFETY: plain syscall on a pid we spawned.
            unsafe { libc::kill(pid.0, libc::SIGHUP) };
        }
    }

    fn create_terminal(self: &Rc<Self>) {
        let gen_ = self.generation.get() + 1;
        self.generation.set(gen_);
        self.host.set_state(State::Connecting);

        let term = build_terminal();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&term)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .overlay_scrolling(true)
            .vexpand(true)
            .hexpand(true)
            .margin_start(12)
            .margin_top(8)
            .margin_end(4)
            .margin_bottom(4)
            .build();

        // Shown over the (still blank) terminal until ssh prints something or gives up:
        // an unreachable host can stay silent for minutes while TCP retries.
        let spinner = gtk::Spinner::builder().spinning(true).build();
        let what = gtk::Label::builder()
            .label(format!("Connecting to {}…", self.host.subtitle()))
            .css_classes(["placeholder-title"])
            .build();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.set_halign(gtk::Align::Center);
        line.append(&spinner);
        line.append(&what);
        let hint = gtk::Label::builder()
            .label("No response yet · Ctrl+Shift+W to cancel")
            .css_classes(["hint"])
            .margin_top(6)
            .opacity(0.0)
            .build();
        let connecting = gtk::Box::new(gtk::Orientation::Vertical, 0);
        connecting.set_halign(gtk::Align::Center);
        connecting.set_valign(gtk::Align::Center);
        connecting.set_can_target(false);
        connecting.add_css_class("connecting");
        connecting.append(&line);
        connecting.append(&hint);

        let overlay = gtk::Overlay::builder().child(&scroller).vexpand(true).hexpand(true).build();
        overlay.add_overlay(&connecting);

        while let Some(child) = self.page.first_child() {
            self.page.remove(&child);
        }
        self.page.append(&overlay);
        *self.terminal.borrow_mut() = term.clone();

        let weak = Rc::downgrade(self);
        let alive = move |w: &Weak<Session>| w.upgrade().filter(|s| s.generation.get() == gen_ && !s.closing.get());
        let done_connecting = {
            let connecting = connecting.downgrade();
            move || {
                if let Some(c) = connecting.upgrade() {
                    c.set_visible(false);
                }
            }
        };

        glib::timeout_add_local_once(std::time::Duration::from_secs(4), {
            let (weak, hint) = (weak.clone(), hint.downgrade());
            move || {
                if let (Some(s), Some(h)) = (alive(&weak), hint.upgrade()) {
                    if s.host.state() == State::Connecting {
                        h.set_opacity(1.0);
                    }
                }
            }
        });

        // Green once ssh has actually written something (banner, prompt, password request).
        // contents-changed also fires on the initial empty layout, so check the cursor moved.
        let first_output: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let id = term.connect_contents_changed({
            let (weak, first_output, done) = (weak.clone(), first_output.clone(), done_connecting.clone());
            move |t| {
                if t.cursor_position() == (0, 0) {
                    return;
                }
                done();
                if let Some(s) = alive(&weak) {
                    if s.host.state() == State::Connecting {
                        s.host.set_state(State::Connected);
                    }
                }
                if let Some(id) = first_output.take() {
                    t.disconnect(id);
                }
            }
        });
        first_output.set(Some(id));

        term.connect_child_exited({
            let weak = weak.clone();
            let done = done_connecting.clone();
            move |_, _status| {
                done();
                if let Some(s) = alive(&weak) {
                    s.pid.set(None);
                    s.host.set_state(State::Exited);
                    (s.on_exit)();
                }
            }
        });

        let mut argv: Vec<String> = vec!["ssh".into()];
        if let Some(cfg) = &self.ssh_config {
            argv.push("-F".into());
            argv.push(cfg.to_string_lossy().into_owned());
        }
        argv.push(self.host.alias.clone());
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let home = glib::home_dir();

        term.spawn_async(
            vte::PtyFlags::DEFAULT,
            home.to_str(),
            &argv,
            &[],
            glib::SpawnFlags::SEARCH_PATH,
            || {},
            -1,
            gio::Cancellable::NONE,
            {
                let term = term.clone();
                move |result| {
                    let Some(s) = alive(&weak) else {
                        if let Ok(pid) = result {
                            unsafe { libc::kill(pid.0, libc::SIGHUP) };
                        }
                        return;
                    };
                    match result {
                        Ok(pid) => s.pid.set(Some(pid)),
                        Err(e) => {
                            done_connecting();
                            term.feed(format!("\x1b[31mCould not start ssh:\x1b[0m {e}\r\n").as_bytes());
                            s.host.set_state(State::Exited);
                            (s.on_exit)();
                        }
                    }
                }
            },
        );
    }
}

fn rgba(hex: &str) -> gdk::RGBA {
    gdk::RGBA::parse(hex).expect("valid color")
}

fn build_terminal() -> vte::Terminal {
    let term = vte::Terminal::builder().hexpand(true).vexpand(true).focusable(true).build();

    term.set_font(Some(&pango::FontDescription::from_string(FONT)));
    let palette: Vec<gdk::RGBA> = PALETTE.iter().map(|c| rgba(c)).collect();
    let palette: Vec<&gdk::RGBA> = palette.iter().collect();
    term.set_colors(Some(&rgba(FOREGROUND)), Some(&rgba(BACKGROUND)), &palette);
    term.set_color_cursor(Some(&rgba(CURSOR)));
    term.set_color_cursor_foreground(Some(&rgba(BACKGROUND)));
    term.set_color_highlight(Some(&rgba(SELECTION)));
    term.set_color_highlight_foreground(None);
    term.set_bold_is_bright(false);
    term.set_cursor_shape(vte::CursorShape::Ibeam);
    term.set_cursor_blink_mode(vte::CursorBlinkMode::On);
    term.set_scrollback_lines(10_000);
    term.set_scroll_on_keystroke(true);
    term.set_scroll_on_output(false);
    term.set_mouse_autohide(true);
    term.set_audible_bell(false);
    term.set_allow_hyperlink(true);

    // Ctrl+click opens URLs (plain text ones and OSC 8 hyperlinks).
    let url_tag = vte::Regex::for_match(URL_PATTERN, PCRE2_MULTILINE)
        .ok()
        .map(|re| {
            let tag = term.match_add_regex(&re, 0);
            term.match_set_cursor_name(tag, "pointer");
            tag
        });
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    click.connect_pressed(move |g, _, x, y| {
        if !g.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
            return;
        }
        let Some(t) = g.widget().and_downcast::<vte::Terminal>() else { return };
        let uri = t.check_hyperlink_at(x, y).or_else(|| match t.check_match_at(x, y) {
            (Some(u), tag) if Some(tag) == url_tag => Some(u),
            _ => None,
        });
        if let Some(uri) = uri {
            g.set_state(gtk::EventSequenceState::Claimed);
            let window = t.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(&uri).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
        }
    });
    term.add_controller(click);

    // Right-click menu: Copy / Paste.
    let actions = gio::SimpleActionGroup::new();
    let copy = gio::SimpleAction::new("copy", None);
    copy.connect_activate({
        let t = term.downgrade();
        move |_, _| {
            if let Some(t) = t.upgrade() {
                t.copy_clipboard_format(vte::Format::Text);
            }
        }
    });
    let paste = gio::SimpleAction::new("paste", None);
    paste.connect_activate({
        let t = term.downgrade();
        move |_, _| {
            if let Some(t) = t.upgrade() {
                t.paste_clipboard();
            }
        }
    });
    term.connect_selection_changed({
        let copy = copy.clone();
        move |t| copy.set_enabled(t.has_selection())
    });
    copy.set_enabled(false);
    actions.add_action(&copy);
    actions.add_action(&paste);
    term.insert_action_group("term", Some(&actions));

    let menu = gio::Menu::new();
    let item = gio::MenuItem::new(Some("Copy"), Some("term.copy"));
    item.set_attribute_value("accel", Some(&"<Control><Shift>c".to_variant()));
    menu.append_item(&item);
    let item = gio::MenuItem::new(Some("Paste"), Some("term.paste"));
    item.set_attribute_value("accel", Some(&"<Control><Shift>v".to_variant()));
    menu.append_item(&item);
    term.set_context_menu_model(Some(&menu));

    term
}
