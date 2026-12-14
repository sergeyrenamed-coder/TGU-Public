use crate::diagnostics::{self, DiagnosticsSnapshot};
use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri::async_runtime::JoinHandle;

const INTERVAL_SECONDS: u64 = 10;
const MAX_EXPORT_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Default)]
struct Shared {
    running: AtomicBool,
    generation: AtomicU64,
    cycles: AtomicU64,
    latest: Mutex<Option<DiagnosticsSnapshot>>,
    history: Mutex<Vec<HistoryPoint>>,
    mode: Mutex<String>,
    last_error: Mutex<Option<String>>,
    output_path: Mutex<Option<String>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default)]
pub struct NetworkMonitorState {
    shared: Arc<Shared>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryPoint { mode: String, timestamp: u64, telegram: usize, youtube: usize, discord: usize, control: usize, dc: usize }

#[derive(Debug, Clone, Serialize)]
pub struct NetworkMonitorView {
    pub running: bool,
    pub interval_seconds: u64,
    pub targets: &'static str,
    pub storage_mode: &'static str,
    pub output_path: Option<String>,
    pub cycles: u64,
    pub latest: Option<DiagnosticsSnapshot>,
    pub last_error: Option<String>,
    pub history: Vec<HistoryPoint>,
    pub mode: String,
}

fn read_lock<T: Clone + Default>(lock: &Mutex<T>) -> T {
    lock.lock().map(|value| value.clone()).unwrap_or_default()
}

fn view(shared: &Shared) -> NetworkMonitorView {
    NetworkMonitorView {
        running: shared.running.load(Ordering::SeqCst),
        interval_seconds: INTERVAL_SECONDS,
        targets: "all",
        storage_mode: "local_export",
        output_path: read_lock(&shared.output_path),
        cycles: shared.cycles.load(Ordering::SeqCst),
        latest: read_lock(&shared.latest),
        last_error: read_lock(&shared.last_error),
        history: read_lock(&shared.history),
        mode: read_lock(&shared.mode),
    }
}

fn export_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir()
        .map_err(|error| format!("App data directory: {error}"))?
        .join("network-monitor");
    fs::create_dir_all(&dir)
        .map_err(|error| format!("Create Network Monitor export directory: {error}"))?;
    Ok(dir.join("network-monitor.jsonl"))
}

fn append_snapshot(path: &PathBuf, snapshot: &serde_json::Value) -> Result<(), String> {
    if let Ok(metadata) = fs::metadata(path) {
        if metadata.len() >= MAX_EXPORT_BYTES {
            let rotated = path.with_extension("jsonl.1");
            let _ = fs::remove_file(&rotated);
            fs::rename(path, rotated)
                .map_err(|error| format!("Rotate Network Monitor export: {error}"))?;
        }
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)
        .map_err(|error| format!("Open Network Monitor export: {error}"))?;
    serde_json::to_writer(&mut file, snapshot)
        .map_err(|error| format!("Serialize Network Monitor snapshot: {error}"))?;
    file.write_all(b"\n")
        .map_err(|error| format!("Append Network Monitor snapshot: {error}"))?;
    file.flush().map_err(|error| format!("Flush Network Monitor export: {error}"))
}

#[tauri::command]
pub fn network_monitor_status(state: State<'_, NetworkMonitorState>) -> NetworkMonitorView {
    view(&state.shared)
}

#[tauri::command]
pub fn network_monitor_start(
    app: AppHandle,
    state: State<'_, NetworkMonitorState>,
) -> Result<NetworkMonitorView, String> {
    if state.shared.running.swap(true, Ordering::SeqCst) {
        return Ok(view(&state.shared));
    }

    let path = match export_path(&app) {
        Ok(path) => path,
        Err(error) => {
            state.shared.running.store(false, Ordering::SeqCst);
            return Err(error);
        }
    };
    *state.shared.output_path.lock().map_err(|_| "Network monitor path lock poisoned".to_string())? =
        Some(path.to_string_lossy().to_string());
    *state.shared.last_error.lock().map_err(|_| "Network monitor error lock poisoned".to_string())? = None;

    let generation = state.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let shared = state.shared.clone();
    let task_app = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(INTERVAL_SECONDS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if !shared.running.load(Ordering::SeqCst)
                || shared.generation.load(Ordering::SeqCst) != generation
            {
                break;
            }

            let lab = serde_json::to_value(crate::dpi_lab::dpi_lab_status(task_app.clone()).await).unwrap_or_default();
            let reference = serde_json::to_value(crate::dpi_reference::dpi_reference_status(task_app.clone()).await).unwrap_or_default();
            let mode = format!("DPI Lab: {}; Reference: {}", if lab["active"].as_bool() == Some(true) { format!("{} / {}", lab["mode"], lab["scope"]) } else { "off".into() }, if reference["active"].as_bool() == Some(true) { reference["strategy"].to_string() } else { "off".into() });
            if let Ok(mut current) = shared.mode.lock() { *current = mode.clone(); }
            match diagnostics::diagnostics_run(task_app.clone()).await {
                Ok(snapshot) => {
                    let mut record = serde_json::to_value(&snapshot).unwrap_or_default();
                    record["monitor_version"] = serde_json::json!("0.3");
                    record["dpi_mode"] = serde_json::json!(&mode);
                    match append_snapshot(&path, &record) {
                        Ok(()) => {
                            shared.cycles.fetch_add(1, Ordering::SeqCst);
                            let mut point = HistoryPoint { mode: mode.clone(), timestamp: snapshot.generated_at_ms, telegram: 0, youtube: 0, discord: 0, control: 0, dc: snapshot.dc_successes };
                            for check in snapshot.network_checks.iter().filter(|c| c.tls_http) {
                                let h = &check.host;
                                if h.contains("telegram") || h == "t.me" { point.telegram += 1; }
                                else if h.contains("discord") { point.discord += 1; }
                                else if h.contains("youtube") || h.contains("youtu.be") || h.contains("ytimg") || h.contains("googlevideo") { point.youtube += 1; }
                                else { point.control += 1; }
                            }
                            if let Ok(mut history) = shared.history.lock() {
                                history.push(point);
                                if history.len() > 120 { history.remove(0); }
                            }
                            if let Ok(mut latest) = shared.latest.lock() {
                                *latest = Some(snapshot);
                            }
                            if let Ok(mut error) = shared.last_error.lock() {
                                *error = None;
                            }
                        }
                        Err(error) => {
                            if let Ok(mut last_error) = shared.last_error.lock() {
                                *last_error = Some(error);
                            }
                        }
                    }
                }
                Err(error) => {
                    if let Ok(mut last_error) = shared.last_error.lock() {
                        *last_error = Some(error);
                    }
                }
            }

            let payload = view(&shared);
            let _ = task_app.emit("network-monitor-update", payload);


        }

        let _ = task_app.emit("network-monitor-update", view(&shared));
    });

    *state.shared.task.lock().map_err(|_| "Network monitor task lock poisoned".to_string())? = Some(task);
    Ok(view(&state.shared))
}

#[tauri::command]
pub fn network_monitor_stop(state: State<'_, NetworkMonitorState>) -> NetworkMonitorView {
    state.shared.running.store(false, Ordering::SeqCst);
    state.shared.generation.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut task) = state.shared.task.lock() {
        if let Some(task) = task.take() {
            task.abort();
        }
    }
    view(&state.shared)
}
