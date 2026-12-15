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
mod tcp_observation;
mod network_monitor;
mod monitor_report;
mod monitor_media;
mod direct_obfuscation;
mod dpi;
mod rnmd_ai;
mod rnmd_replay;
const RNMD_VERSION: &str = "0.9.0";
mod nvidia_http;
mod nvidia_reply;
mod dpi_lab;
mod double_split;
mod dpi_reference;
mod packet_bundle;
mod system_pac;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(engine::EngineState::default())
        .manage(dpi_lab::LabState::default())
        .manage(dpi_reference::ReferenceState::default())
        .manage(system_pac::RecoveryStatus::default())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            use tauri::Manager;
            let message=system_pac::recover(app.handle());
            if let Ok(mut status)=app.state::<system_pac::RecoveryStatus>().0.lock(){*status=message;}
            tray::install(app)
        })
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
            dpi_reference::dpi_reference_status,
            dpi_reference::dpi_reference_start,
            dpi_reference::dpi_reference_stop,
            dpi_reference::dpi_reference_check
        ])
        .run(tauri::generate_context!())
        .expect("error while running TGU Desktop");
}
