#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod adblock_resources;
mod app;
mod downloads;
mod platform;
mod profiles;
mod storage;
mod tabs;
mod ui_bridge;
mod url_util;
mod youtube;

fn main() {
    if let Err(err) = app::run() {
        eprintln!("Lumen fatal error: {err}");
        std::process::exit(1);
    }
}
