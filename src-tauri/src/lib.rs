mod backend;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::Manager;
use tauri::webview::PageLoadEvent;

#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let startup_pending = Arc::new(AtomicBool::new(true));
    let startup_timeout = startup_pending.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(backend::Backend::default())
        .setup(move |app| {
            if let Some(window) = app.get_webview_window("main") {
                tauri::async_runtime::spawn(async move {
                    // A stalled page load must not leave the window hidden indefinitely.
                    tokio::time::sleep(Duration::from_secs(8)).await;
                    if startup_timeout.swap(false, Ordering::Relaxed) {
                        if let Err(error) = window.show() {
                            startup_timeout.store(true, Ordering::Relaxed);
                            eprintln!("Could not show the main window: {error}");
                        }
                    }
                });
            }
            Ok(())
        })
        .on_page_load(move |webview, event| {
            if webview.label() == "main"
                && matches!(event.event(), PageLoadEvent::Finished)
                && startup_pending.swap(false, Ordering::Relaxed)
            {
                let window = webview.window();
                if let Err(error) = window.show() {
                    startup_pending.store(true, Ordering::Relaxed);
                    eprintln!("Could not show the main window: {error}");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            greet,
            backend::start_localsend,
            backend::get_localsend_network,
            backend::stop_localsend,
            backend::discover_localsend,
            backend::list_localsend_peers,
            backend::connect_localsend_peer,
            backend::transfer::pick_localsend_files,
            backend::transfer::send_localsend_files,
            backend::transfer::respond_localsend_offer,
            backend::transfer::cancel_localsend_transfer,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
