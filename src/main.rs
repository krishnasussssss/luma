#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod adblock_resources;
mod app;
mod downloads;
mod extensions;
mod platform;
mod profiles;
mod storage;
mod tabs;
mod ui_bridge;
mod url_util;
mod youtube;

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let log_dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Lumen");
        let _ = std::fs::create_dir_all(&log_dir);
        let msg = format!("[Lumen panic] {info}\n");
        let _ = std::fs::write(log_dir.join("last_panic.log"), msg.as_bytes());
        eprintln!("{msg}");
    }));

    if let Err(err) = app::run() {
        eprintln!("Lumen fatal error: {err}");
        std::process::exit(1);
    }
}
