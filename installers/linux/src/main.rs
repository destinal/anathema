//! Anathema USB Installer for Linux: GTK4. It puts the Anathema online installer on a USB drive by running the
//! `anathema-flash` program next to it and showing what it reports (apps/shared/FLASHER.md).
//!
//!   anathema-installer                       the window
//!   ANATHEMA_FLASH_AUTORUN=1 anathema-installer   (debug builds) the whole flow with no window; exit 0 at Done, 1 otherwise

mod controller;
mod fonts;
mod licenses;
mod ui;
mod widgets;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;

const CSS: &str = include_str!("style.css");

fn main() -> glib::ExitCode {
    let mut args: Vec<String> = std::env::args().collect();
    let prog = args.remove(0);
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("usage: anathema-installer\n\nANATHEMA_FLASH=/path/to/anathema-flash  use that helper when none is next to this program");
        return glib::ExitCode::SUCCESS;
    }
    // auto mode (CI): the whole flow with no window and no clicks. Debug builds only: a release build must never
    // erase the first drive it sees because of an environment variable.
    if std::env::var("ANATHEMA_FLASH_AUTORUN").is_ok_and(|v| v == "1") {
        if !cfg!(debug_assertions) {
            eprintln!("ANATHEMA_FLASH_AUTORUN works in debug builds only");
            return glib::ExitCode::from(2);
        }
        let code = controller::run_auto(controller::find_helper().ok(), controller::cache_dir(), &mut std::io::stdout());
        return glib::ExitCode::from(code);
    }
    force_light();
    fonts::register();
    let app = gtk::Application::builder().application_id("net.summyt.anathema.installer").flags(gtk::gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_startup(|_| load_css());
    app.connect_activate(ui::build);
    let code = app.run_with_args(&[prog]);
    fonts::cleanup();
    code
}

/// Light only (DESIGN.md 9.5): GTK's own theme in its light variant, whatever the desktop's theme and colour scheme
/// or GTK_THEME say, unless the desktop asks for high contrast, which overrides the brand.
fn force_light() {
    if std::env::var("GTK_THEME").is_ok_and(|t| t.to_lowercase().contains("highcontrast")) {
        return;
    }
    let hc = gtk::gio::SettingsSchemaSource::default()
        .and_then(|src| src.lookup("org.gnome.desktop.a11y.interface", true))
        .map(|schema| gtk::gio::Settings::new_full(&schema, None::<&gtk::gio::SettingsBackend>, None).boolean("high-contrast"))
        .unwrap_or(false);
    if !hc {
        std::env::set_var("GTK_THEME", "Adwaita:light");
    }
}

#[allow(deprecated)]
fn load_css() {
    // no hinting: stems keep the weight they have in the outlines, as on the mac
    if let Some(s) = gtk::Settings::default() {
        s.set_gtk_xft_hinting(0);
        s.set_gtk_xft_hintstyle(Some("hintnone"));
        s.set_gtk_xft_antialias(1);
        s.set_gtk_xft_rgba(Some("none"));
        s.set_gtk_hint_font_metrics(false);
        s.set_gtk_application_prefer_dark_theme(false);
        if !ui::high_contrast_wanted() {
            s.set_gtk_theme_name(Some("Adwaita"));
        }
    }
    gtk::Window::set_default_icon_name("net.summyt.anathema.installer");
    let p = gtk::CssProvider::new();
    p.load_from_data(CSS);
    if let Some(d) = gdk::Display::default() {
        // above ~/.config/gtk-4.0/gtk.css: a theme put there would otherwise repaint parts of the window
        gtk::style_context_add_provider_for_display(&d, &p, gtk::STYLE_PROVIDER_PRIORITY_USER + 1);
    }
}
