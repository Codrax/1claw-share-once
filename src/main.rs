// no windows_subsystem attribute: the binary doubles as a CLI

mod api;
mod app;
mod cli;
mod config;
mod share;
mod theme;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Share Once")
            .with_app_id("share-once")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([860.0, 540.0]),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native("Share Once", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc))))) {
        eprintln!("share-once: {e}");
        std::process::exit(1);
    }
}
