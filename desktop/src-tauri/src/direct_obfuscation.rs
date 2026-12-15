//! Windows RNMD Direct. Uses the shared loopback listener and PAC recovery guard.
use crate::{diagnostics, dpi_lab, dpi_reference};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

// Only record boundaries change. The TLS handshake transcript, certificates
// and subsequent encrypted application data belong to the two endpoints.
pub(crate) fn handshake_records(payload: &[u8], name_start: usize, name_len: usize) -> Vec<&[u8]> {
    let name_end = name_start + name_len;
    let mut records = vec![&payload[..4], &payload[4..name_start]];
    records.extend(payload[name_start..name_end].chunks(4));
    if name_end < payload.len() {
        records.push(&payload[name_end..]);
    }
    records
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Control,
    Nvidia,
    Rnmd,
    #[default]
    Paced,
}

impl Profile {
    pub fn id(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Nvidia => "nvidia",
            Self::Rnmd => "rnmd",
            Self::Paced => "paced",
        }
    }
}

// These are socket writes. TCP may merge them or segment them differently.
// Bound the number of sleeps even for a large browser handshake.
pub(crate) const WRITE_GAP: std::time::Duration = std::time::Duration::from_millis(10);
pub(crate) fn paced_chunks(record: &[u8]) -> std::slice::Chunks<'_, u8> {
    let chunk_size = record.len().div_ceil(16).max(32);
    record.chunks(chunk_size)
}

#[derive(Default, Serialize)]
pub(crate) struct Transport {
    pub profile: Profile,
    pub ai: Option<crate::rnmd_ai::View>,
    #[serde(skip)]
    pub controller: Option<std::sync::Arc<crate::rnmd_ai::Controller>>,
    pub googlevideo_app_bytes_down: u64,
    pub discord_app_bytes_down: u64,
    pub paced: u64,
    pub session: u64,
    pub control: bool,
    #[serde(skip)]
    pub probes: std::sync::Arc<diagnostics::ProbeRegistry>,
    pub active: bool,
    pub system_pac: bool,
    pub connected: u64,
    pub modified: u64,
    pub responses: u64,
    pub message: String,
    pub pac_message: String,
}

impl Transport {
    pub(crate) fn mode(&self) -> &'static str {
        self.profile.id()
    }
}

#[derive(Serialize)]
pub struct DirectStatus {
    #[serde(flatten)]
    transport: Transport,
    phase: &'static str,
    baseline: Option<diagnostics::DiagnosticsSnapshot>,
}

#[derive(Default)]
pub struct DirectState(Mutex<Option<diagnostics::DiagnosticsSnapshot>>);

#[tauri::command]
pub async fn direct_engine_status(app: AppHandle) -> DirectStatus {
    let transport = app.state::<dpi_lab::LabState>().rnmd_status().await;
    let baseline = app.state::<DirectState>().0.lock().await.clone();
    let phase = if transport.active {
        "running"
    } else if transport.session != 0 {
        "stopped"
    } else if baseline.is_some() {
        "baseline_ready"
    } else {
        "idle"
    };
    DirectStatus { transport, phase, baseline }
}

async fn require_idle(app: &AppHandle) -> Result<(), String> {
    if app.state::<dpi_lab::LabState>().active().await
        || app.state::<dpi_reference::ReferenceState>().active().await
    {
        return Err("Сначала останови текущий сетевой режим.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn direct_engine_baseline(app: AppHandle) -> Result<DirectStatus, String> {
    let _mode = dpi_reference::MODE_LOCK.lock().await;
    require_idle(&app).await?;
    let snapshot = diagnostics::diagnostics_run(app.clone()).await?;
    *app.state::<DirectState>().0.lock().await = Some(snapshot);
    Ok(direct_engine_status(app).await)
}

#[tauri::command]
pub async fn direct_engine_start(
    app: AppHandle, system_pac: Option<bool>, control: Option<bool>, profile: Option<Profile>,
    nvidia_model: Option<String>, nvidia_opt_in: Option<bool>,
) -> Result<DirectStatus, String> {
    let _mode = dpi_reference::MODE_LOCK.lock().await;
    require_idle(&app).await?;
    // Older clients supplied only the control flag.
    let selected = profile.unwrap_or(match control {
        Some(true) => Profile::Control,
        _ => Profile::Rnmd,
    });
    let controller = if selected == Profile::Nvidia {
        if nvidia_opt_in != Some(true) { return Err("Подтверди отправку сводных показателей в NVIDIA.".into()); }
        let model = nvidia_model.ok_or("Выбери модель NVIDIA.")?;
        Some(std::sync::Arc::new(crate::rnmd_ai::Controller::new(model)?))
    } else { None };
    dpi_lab::start_rnmd(app.clone(), system_pac.unwrap_or(false), selected, controller).await?;
    Ok(direct_engine_status(app).await)
}

#[tauri::command]
pub async fn direct_engine_stop(app: AppHandle) -> DirectStatus {
    let _mode = dpi_reference::MODE_LOCK.lock().await;
    let lab = app.state::<dpi_lab::LabState>();
    if lab.rnmd_status().await.active {
        lab.stop().await;
    }
    direct_engine_status(app).await
}
