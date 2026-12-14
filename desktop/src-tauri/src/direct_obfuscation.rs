//! RNMD Direct Obfuscation Engine 0.1 — diagnostic foundation.
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

#[derive(Clone, Default, Serialize)]
pub struct DirectStatus {
    pub active: bool,
    pub phase: String,
    pub baseline: Option<crate::diagnostics::DiagnosticsSnapshot>,
}

#[derive(Default)]
pub struct DirectState(Mutex<DirectStatus>);

#[tauri::command]
pub async fn direct_engine_status(app: AppHandle) -> DirectStatus {
    app.state::<DirectState>().0.lock().await.clone()
}

#[tauri::command]
pub async fn direct_engine_start(app: AppHandle) -> Result<DirectStatus, String> {
    let _mode = crate::dpi_reference::MODE_LOCK.lock().await;
    if app.state::<crate::dpi_lab::LabState>().active().await
        || app.state::<crate::dpi_reference::ReferenceState>().active().await {
        return Err("Stop existing DPI engines before collecting a direct baseline.".into());
    }
    let state = app.state::<DirectState>();
    let mut status = state.0.lock().await;
    let baseline = crate::diagnostics::diagnostics_run(app.clone()).await?;
    *status = DirectStatus {
        active: false,
        phase: "baseline_ready".into(),
        baseline: Some(baseline),
    };
    Ok(status.clone())
}

#[tauri::command]
pub async fn direct_engine_stop(app: AppHandle) -> DirectStatus {
    let state = app.state::<DirectState>();
    let mut status = state.0.lock().await;
    status.active = false;
    status.phase = "stopped".into();
    status.clone()
}
