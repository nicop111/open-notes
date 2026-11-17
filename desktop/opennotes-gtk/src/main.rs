// Windows: no console window next to the app (release builds; debug builds keep it for logs).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> gtk::glib::ExitCode {
    opennotes_gtk::run()
}
