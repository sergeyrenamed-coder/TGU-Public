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
    summary: Mutex<std::collections::BTreeMap<String, SummaryRow>>,
    last_error: Mutex<Option<String>>,
    output_path: Mutex<Option<String>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default, Clone, Serialize)]
struct SummaryRow {
    bytes_up: u64,
    bytes_down: u64,
    modified: u64,
    paced_connections: u64,
    paced_writes: u64,
    with_reply: u64,
    http_codes: std::collections::BTreeMap<u16, u64>,
    checks: u64,
    successes: u64,
    outcomes: std::collections::BTreeMap<String, u64>,
    stage_ms: std::collections::BTreeMap<String, (u64, u64)>,
}

fn update_summary(shared: &Shared, path: &PathBuf, snapshot: &DiagnosticsSnapshot, mode: &str) -> Result<(), String> {
    let mut rows = shared.summary.lock().map_err(|e| e.to_string())?;
    let direct = snapshot.network_checks.iter().map(|check| ("direct", check));
    let routed = snapshot.rnmd_checks.iter().map(|check| (snapshot.rnmd_mode.unwrap_or("rnmd"), check));
    for (route, c) in direct.chain(routed) {
        let row = rows.entry(format!("{mode} | {route} | {}", c.host)).or_default();
        row.checks += 1;
        row.successes += u64::from(c.tls_http);
        *row.outcomes.entry(format!("{}:{}", c.failed_stage.as_deref().unwrap_or("complete"), c.outcome)).or_default() += 1;
        if let Some(proxy) = &c.proxy {
            row.bytes_up += proxy.bytes_up;
            row.bytes_down += proxy.bytes_down;
            row.modified += u64::from(proxy.modified);
            row.paced_connections += u64::from(proxy.paced_ms.is_some());
            row.paced_writes += proxy.paced_writes;
            row.with_reply += u64::from(proxy.bytes_down > 0);
        }
        if let Some(code) = c.http_status {
            *row.http_codes.entry(code).or_default() += 1;
        }
        for (stage, ms) in [
            ("dns", c.dns_ms), ("tcp", c.tcp_ms), ("connect", c.connect_ms),
            ("paced_send", c.proxy.as_ref().and_then(|p| p.paced_ms)),
            ("first_reply", c.proxy.as_ref().and_then(|p| p.first_reply_ms)),
            ("tls", c.tls_ms), ("http", c.http_ms),
        ] {
            if let Some(ms) = ms {
                let pair = row.stage_ms.entry(stage.into()).or_default();
                pair.0 += ms;
                pair.1 += 1;
            }
        }
    }
    for c in &snapshot.dc_checks {
        let row = rows.entry(format!("{mode} | {}:{}", c.address, c.port)).or_default();
        row.checks += 1;
        row.successes += u64::from(c.reachable);
        *row.outcomes.entry(c.outcome.clone()).or_default() += 1;
        let pair = row.stage_ms.entry("tcp".into()).or_default();
        pair.0 += c.elapsed_ms;
        pair.1 += 1;
    }
    let report = serde_json::json!({"monitor_version":"0.6","scope":"application_session","generated_at_ms":snapshot.generated_at_ms,"stage_ms_format":["sum_ms","sample_count"],"targets": &*rows});
    let bytes = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    fs::write(path.with_file_name("network-monitor-summary.json"), bytes).map_err(|e| e.to_string())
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
            let lab_state = task_app.state::<crate::dpi_lab::LabState>();
            let direct = lab_state.rnmd_status().await;
            let phase = if direct.active { "running" } else { "off" };
            let mode = if direct.active {
                format!("RNMD 0.4 · Direct / {}", direct.mode())
            } else {
                format!("{mode}; RNMD: {phase}")
            };
            match diagnostics::run_checks(direct.active.then_some(&direct)).await {
                Ok(snapshot) => {
                    let current = lab_state.rnmd_status().await;
                    if current.session != direct.session || current.active != direct.active
                        || !shared.running.load(Ordering::SeqCst)
                        || shared.generation.load(Ordering::SeqCst) != generation
                    {
                        continue;
                    }
                    let mut record = serde_json::to_value(&snapshot).unwrap_or_default();
                    record["monitor_version"] = serde_json::json!("0.6");
                    record["dpi_mode"] = serde_json::json!(&mode);
                    record["rnmd_version"] = serde_json::json!("0.4");
                    record["rnmd_active"] = serde_json::json!(direct.active);
                    record["rnmd_phase"] = serde_json::json!(phase);
                    record["rnmd_system_pac"] = serde_json::json!(direct.system_pac);
                    record["rnmd_paced_total"] = serde_json::json!(current.paced);
                    record["rnmd_modified_total"] = serde_json::json!(current.modified);
                    match append_snapshot(&path, &record) {
                        Ok(()) => {
                            if let Ok(mut current_mode) = shared.mode.lock() {
                                *current_mode = mode.clone();
                            }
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
                            let summary_error = update_summary(&shared, &path, &snapshot, &mode).err();
                            if let Ok(mut latest) = shared.latest.lock() {
                                *latest = Some(snapshot);
                            }
                            if let Ok(mut error) = shared.last_error.lock() {
                                *error = summary_error;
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
