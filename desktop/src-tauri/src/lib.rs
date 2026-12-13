mod engine;
mod tray;
mod proxy;
mod ru_health;
mod rnmd_id;
mod secure_session;
mod warm_standby;
mod profiles;
mod settings;
mod diagnostics;
mod dpi;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(engine::EngineState::default())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| tray::install(app))
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            settings::settings_load,
            settings::settings_save,
            diagnostics::diagnostics_run,
            engine::engine_status,
            engine::engine_start,
            engine::engine_stop,
            engine::engine_open_in_telegram,
            engine::engine_open_in_telegram_if_needed,
            rnmd_id::rnmd_login,
            rnmd_id::rnmd_status,
            rnmd_id::rnmd_logout,
            dpi::dpi_probe
        ])
        .run(tauri::generate_context!())
        .expect("error while running TGU Desktop");
}
