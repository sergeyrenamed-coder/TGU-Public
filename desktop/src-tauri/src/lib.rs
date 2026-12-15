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
mod rnmd_ai;
mod rnmd_replay;
const RNMD_VERSION: &str = "0.9.0";
mod nvidia_http;
mod nvidia_reply;
mod dpi;
mod dpi_lab;
mod double_split;
mod dpi_reference;
mod packet_bundle;
mod system_pac;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(engine::EngineState::default())
        .manage(rnmd_replay::ReplayState::default())
        .manage(network_monitor::NetworkMonitorState::default())
        .manage(direct_obfuscation::DirectState::default())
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
            rnmd_ai::nvidia_key_present,
            rnmd_ai::nvidia_save_key,
            rnmd_ai::nvidia_delete_key,
            rnmd_ai::nvidia_test,
            rnmd_ai::nvidia_retry,
            rnmd_replay::replay_start,
            rnmd_replay::replay_status,
            rnmd_replay::replay_stop,
            direct_obfuscation::direct_engine_status,
            direct_obfuscation::direct_engine_baseline,
            direct_obfuscation::direct_engine_start,
            direct_obfuscation::direct_engine_stop,
            network_monitor::network_monitor_status,
            network_monitor::network_monitor_start,
            network_monitor::network_monitor_stop,
            engine::engine_status,
            engine::engine_start,
            engine::engine_stop,
            engine::engine_open_in_telegram,
            engine::engine_open_in_telegram_if_needed,
            rnmd_id::rnmd_login,
            rnmd_id::rnmd_status,
            rnmd_id::rnmd_logout,
            dpi::dpi_probe,
            dpi_lab::dpi_lab_start,
            dpi_lab::dpi_lab_status,
            dpi_lab::dpi_lab_stop,
            system_pac::dpi_pac_recovery,
            dpi_reference::dpi_reference_status,
            dpi_reference::dpi_reference_start,
            dpi_reference::dpi_reference_stop,
            dpi_reference::dpi_reference_check
        ])
        .run(tauri::generate_context!())
        .expect("error while running TGU Desktop");
}
