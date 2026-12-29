// Do not open a console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use eframe::egui::ViewportBuilder;
use pagetrim::app::{App, Startup};
use pagetrim::settings::Settings;

const USAGE: &str = "\
Usage: pagetrim [-e] [FILE]

  FILE        open this PDF file
  -e          show the open dialog, starting in the directory of FILE
  -h, --help  show this help";

fn main() -> eframe::Result {
    let mut startup = Startup::default();
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("-e" | "-E") => startup.show_open_dialog = true,
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => startup.file = Some(PathBuf::from(argument)),
        }
    }

    let settings = Settings::load_default();
    let window = settings.window();
    let mut viewport = ViewportBuilder::default()
        .with_title("Pagetrim")
        .with_inner_size(window.size)
        .with_min_inner_size([400.0, 300.0])
        .with_maximized(window.maximized);
    if let Some(position) = window.position {
        viewport = viewport.with_position(position);
    }
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../res/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "pagetrim",
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, settings, startup)))),
    )
}
