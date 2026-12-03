#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
mod gui_egui;
#[cfg(windows)]
mod gui_win;

#[cfg(windows)]
fn main() {
    gui_win::run();
}

#[cfg(not(windows))]
fn main() -> eframe::Result {
    gui_egui::run()
}
