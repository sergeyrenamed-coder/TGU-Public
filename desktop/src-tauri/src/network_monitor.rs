use crate::diagnostics::{self, DiagnosticsSnapshot};
use crate::monitor_report::{metrics, Metrics, Network, Report};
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
    network: Mutex<Network>,
    report: Mutex<Report>,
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
    tcp_samples: u64,
    tcp_sample_errors: u64,
    tcp_bytes_out: u64,
    tcp_bytes_in: u64,
    retrans_bytes: u64,
    with_retransmissions: u64,
    timeout_episodes: u64,
    late_tls: u64,
    tls_timeouts: u64,
    upstream_resets: u64,
    upstream_eof: u64,
    direct_only: u64,
    proxy_only: u64,
    both_replied: u64,
    neither_replied: u64,
    same_ip: u64,
    different_ip: u64,
    unknown_ip: u64,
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
    accumulate(&mut rows, snapshot, mode);
    let comparison = read_lock(&shared.report);
    let report = serde_json::json!({
        "network_comparison": &comparison,
        "monitor_version":"0.9", "tls_timeout_ms":6000,
        "success_criteria":{"https":"any_http_status","websocket":"gateway_hello","dc":"tcp_connect","media":"verified_image"},
        "scope":"application_session", "generated_at_ms":snapshot.generated_at_ms,
        "stage_ms_format":["sum_ms","sample_count"], "targets": &*rows
    });
    let bytes = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    fs::write(path.with_file_name("network-monitor-summary.json"), bytes).map_err(|e| e.to_string())?;
    fs::write(path.with_file_name("network-monitor-report.txt"), comparison.text(snapshot.generated_at_ms))
        .map_err(|e| e.to_string())
}

fn accumulate(rows: &mut std::collections::BTreeMap<String, SummaryRow>, snapshot: &DiagnosticsSnapshot, mode: &str) {
    let direct = snapshot.network_checks.iter().map(|check| ("direct", check));
    let routed = snapshot.rnmd_checks.iter().map(|check| (snapshot.rnmd_mode.unwrap_or("rnmd"), check));
    let gateway = snapshot.gateway_checks.iter().chain(&snapshot.extended_checks).map(|check| {
        let route = if check.proxy.is_some() { snapshot.rnmd_mode.unwrap_or("rnmd") } else { "direct" };
        (route, check)
    });
    for (route, c) in direct.chain(routed).chain(gateway) {
        let mode = if c.websocket { format!("{mode} | WebSocket") }
            else if c.media { format!("{mode} | Media") }
            else if let Some(family) = c.family { format!("{mode} | {family:?}") }
            else { mode.to_owned() };
        let row = rows.entry(format!("{mode} | {route} | {}", c.host)).or_default();
        row.checks += 1;
        let success = |check: &diagnostics::NetworkCheck| {
            if check.websocket { check.outcome == "gateway_hello" } else if check.media { check.outcome == "media_ok" } else { check.tls_http }
        };
        row.successes += u64::from(success(c));
        row.late_tls += u64::from(c.tls_version.is_some() && c.tls_ms.is_some_and(|ms| ms > 3000));
        row.tls_timeouts += u64::from(c.failed_stage.as_deref() == Some("tls") && c.outcome == "timeout");
        row.tcp_sample_errors += u64::from(c.tcp_info.error.is_some());
        if let Some(tcp) = &c.tcp_info.latest {
            row.tcp_samples += 1;
            row.tcp_bytes_out += tcp.bytes_out;
            row.tcp_bytes_in += tcp.bytes_in;
            row.retrans_bytes += u64::from(tcp.retrans_bytes);
            row.with_retransmissions += u64::from(tcp.retrans_bytes > 0);
            row.timeout_episodes += u64::from(tcp.timeout_episodes);
        }
        let reset = match &c.proxy {
            Some(proxy) => proxy.upstream_error == Some("reset"),
            None => c.io_error == Some("reset"),
        };
        row.upstream_resets += u64::from(reset);
        if c.proxy.is_some() {
            let peers = if c.websocket { &snapshot.gateway_checks }
                else if c.family.is_some() || c.media { &snapshot.extended_checks }
                else { &snapshot.network_checks };
            if let Some(plain) = peers.iter().find(|t| t.proxy.is_none() && t.host == c.host && t.family == c.family && t.media == c.media) {
                match (success(plain), success(c)) {
                    (true, false) => row.direct_only += 1,
                    (false, true) => row.proxy_only += 1,
                    (true, true) => row.both_replied += 1,
                    (false, false) => row.neither_replied += 1,
                }
                match (&plain.remote_address, &c.remote_address) {
                    (Some(a), Some(b)) if a == b => row.same_ip += 1,
                    (Some(_), Some(_)) => row.different_ip += 1,
                    _ => row.unknown_ip += 1,
                }
            }
        }
        *row.outcomes.entry(format!("{}:{}", c.failed_stage.as_deref().unwrap_or("complete"), c.outcome)).or_default() += 1;
        if let Some(proxy) = &c.proxy {
            row.upstream_eof += u64::from(proxy.upstream_eof);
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
            ("rtt", c.tcp_info.latest.as_ref().map(|t| u64::from(t.rtt_us) / 1000)),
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
}

#[derive(Default)]
pub struct NetworkMonitorState {
    shared: Arc<Shared>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryPoint { network: Network, direct: Metrics, proxy: Metrics, mode: String, timestamp: u64, telegram: usize, youtube: usize, discord: usize, control: usize, dc: usize }

#[derive(Debug, Clone, Serialize)]
pub struct NetworkMonitorView {
    pub network: Network,
    pub report: Report,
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
        network: read_lock(&shared.network),
        report: read_lock(&shared.report),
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

pub(crate) fn export_path(app: &AppHandle) -> Result<PathBuf, String> {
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
    network: Option<Network>,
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

    let network = network.unwrap_or_default();
    *state.shared.network.lock().map_err(|e| e.to_string())? = network;
    let generation = state.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let shared = state.shared.clone();
    let task_app = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(INTERVAL_SECONDS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_extended = None::<(Option<u64>, std::time::Instant)>;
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
            let controller = direct.controller.as_ref().filter(|_| direct.active);
            let plan = match controller {
                Some(ai) => Some(ai.begin_monitor(generation, &path, network.label()).await),
                None => None,
            };
            let phase = if direct.active { "running" } else { "off" };
            let profile = if direct.active {
                let pac = if direct.system_pac { "PAC" } else { "только монитор" };
                let label = plan.map(|p| format!(" · {}", p.label())).unwrap_or_default();
                format!("RNMD {} · {}{label} · {pac}", crate::RNMD_VERSION, direct.mode())
            } else if lab["active"].as_bool() == Some(true) || reference["active"].as_bool() == Some(true) {
                format!("{mode} · RNMD off")
            } else {
                "Без RNMD".to_string()
            };
            let mode = format!("{} · {profile}", network.label());
            let session = direct.active.then_some(direct.session);
            let extended = !last_extended.is_some_and(|(previous, time)| {
                session == previous && time.elapsed() < Duration::from_secs(60)
            });
            let cycle_start = std::time::Instant::now();
            match diagnostics::run_cycle(direct.active.then_some(&direct), extended).await {
                Ok(mut snapshot) => {
                    let current = lab_state.rnmd_status().await;
                    if current.session != direct.session || current.active != direct.active
                        || !shared.running.load(Ordering::SeqCst)
                        || shared.generation.load(Ordering::SeqCst) != generation
                    {
                        continue;
                    }
                    let mut record = serde_json::to_value(&snapshot).unwrap_or_default();
                    record["monitor_version"] = serde_json::json!("0.9");
                    record["network_label"] = serde_json::json!(network);
                    record["dpi_mode"] = serde_json::json!(&mode);
                    record["rnmd_version"] = serde_json::json!(crate::RNMD_VERSION);
                    if let Some(plan) = plan { record["nvidia_plan"] = serde_json::json!(plan); }
                    record["tls_timeout_ms"] = serde_json::json!(6000);
                    record["app_bytes_down_session"] = serde_json::json!({
                        "googlevideo":current.googlevideo_app_bytes_down,
                        "discord":current.discord_app_bytes_down,
                    });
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
                            if extended { last_extended = Some((session, cycle_start)); }
                            if let Ok(mut report) = shared.report.lock() {
                                report.record(network, &profile, &snapshot);
                            }
                            let mut point = HistoryPoint {
                                network, direct: metrics(&snapshot.network_checks), proxy: metrics(&snapshot.rnmd_checks),
                                mode: mode.clone(), timestamp: snapshot.generated_at_ms, telegram: 0, youtube: 0, discord: 0, control: 0, dc: snapshot.dc_successes };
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
                            if let Some(ai) = controller {
                                ai.finish_monitor(generation, &snapshot, &path, network.label()).await;
                            }
                            let summary_error = update_summary(&shared, &path, &snapshot, &mode).err();
                            if let Ok(mut latest) = shared.latest.lock() {
                                // Cache only for the UI, after writing the original probes once.
                                if snapshot.extended_checks.is_empty() {
                                    if let Some(prev) = latest.as_ref().filter(|s| s.rnmd_session == snapshot.rnmd_session) {
                                        snapshot.extended_checks.clone_from(&prev.extended_checks);
                                        snapshot.extended_at_ms = prev.extended_at_ms;
                                    }
                                }
                                if snapshot.gateway_checks.is_empty() && direct.active {
                                    if let Some(prev) = latest.as_ref().filter(|s| s.rnmd_session == snapshot.rnmd_session) {
                                        snapshot.gateway_checks.clone_from(&prev.gateway_checks);
                                        snapshot.gateway_checked_at_ms = prev.gateway_checked_at_ms;
                                    }
                                }
                                *latest = Some(snapshot);
                            }
                            if let Ok(mut error) = shared.last_error.lock() {
                                *error = summary_error;
                            }
                        }
                        Err(error) => {
                            if let Some(ai) = controller { ai.failed_cycle(generation); }
                            if let Ok(mut last_error) = shared.last_error.lock() {
                                *last_error = Some(error);
                            }
                        }
                    }
                }
                Err(error) => {
                    if let Some(ai) = controller { ai.failed_cycle(generation); }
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
pub async fn network_monitor_stop(app: AppHandle, state: State<'_, NetworkMonitorState>) -> Result<NetworkMonitorView, String> {
    state.shared.running.store(false, Ordering::SeqCst);
    state.shared.generation.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut task) = state.shared.task.lock() {
        if let Some(task) = task.take() {
            task.abort();
        }
    }
    let direct = app.state::<crate::dpi_lab::LabState>().rnmd_status().await;
    if let Some(ai) = direct.controller { ai.pause(); }
    Ok(view(&state.shared))
}

#[cfg(test)]
mod tests {
    use super::*;
    use diagnostics::{NetworkCheck, ProxyDetails};

    #[test]
    fn summary_keeps_http_websocket_and_upstream_errors_separate() {
        let direct = NetworkCheck {
            host: "gateway.discord.gg".into(), remote_address: Some("192.0.2.1".into()),
            tls_http: true, http_status: Some(404), ..Default::default()
        };
        let proxy = NetworkCheck {
            host: direct.host.clone(), remote_address: Some("192.0.2.2".into()),
            proxy: Some(ProxyDetails { upstream_error: Some("reset"), ..Default::default() }),
            ..Default::default()
        };
        let ws = NetworkCheck {
            websocket: true, http_status: Some(101), outcome: "unexpected_message".into(),
            ..direct.clone()
        };
        let snapshot = DiagnosticsSnapshot {
            network_checks: vec![direct], rnmd_checks: vec![proxy], gateway_checks: vec![ws],
            rnmd_mode: Some("control"), ..Default::default()
        };
        let mut rows = std::collections::BTreeMap::new();
        accumulate(&mut rows, &snapshot, "test");
        assert_eq!(rows["test | direct | gateway.discord.gg"].successes, 1);
        assert_eq!(rows["test | WebSocket | direct | gateway.discord.gg"].successes, 0);
        let routed = &rows["test | control | gateway.discord.gg"];
        assert_eq!((routed.direct_only, routed.different_ip, routed.upstream_resets), (1, 1, 1));
        assert!(!serde_json::to_string(&rows).unwrap().contains("192.0.2."));
    }
}
