mod host;
mod session;
mod ssh_config;
mod window;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

const APP_ID: &str = "dev.sshdeck.SshDeck";

fn main() -> glib::ExitCode {
    // Every launch gets its own window and sessions (no D-Bus single-instance hand-off).
    let app = gtk::Application::new(Some(APP_ID), gio::ApplicationFlags::NON_UNIQUE);
    app.connect_startup(|_| {
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(true);
        }
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().expect("a display"),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    app.connect_activate(|app| {
        let deck = window::Deck::new(app);
        deck.window.present();
        // The window owns everything through signal closures holding weak refs; keep the Deck alive with it.
        unsafe { deck.window.set_data("deck", deck.clone()) };
    });
    app.run()
}
