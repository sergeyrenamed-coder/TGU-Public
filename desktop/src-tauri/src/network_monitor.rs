use futures_util::stream::{FuturesUnordered, StreamExt};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::Write,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt},
    net::{lookup_host, TcpStream},
    process::Command,
    sync::{Mutex, Semaphore},
    time::{interval, timeout, MissedTickBehavior},
};
use tokio_rustls::{
    rustls::{pki_types::ServerName, ClientConfig, RootCertStore},
    TlsConnector,
};
use zip::{write::SimpleFileOptions, ZipWriter};

const MONITOR_INTERVAL: Duration = Duration::from_secs(10);
const DNS_TIMEOUT: Duration = Duration::from_millis(1500);
const TCP_TIMEOUT: Duration = Duration::from_secs(2);
const PROXY_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const TLS_TIMEOUT: Duration = Duration::from_millis(2500);
const HTTP_TIMEOUT: Duration = Duration::from_secs(3);
const ICMP_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_PARALLEL_PROBES: usize = 8;
const RETENTION_DAYS: u64 = 30;
const USER_AGENT: &str = "RNMD-Network-Monitor/1.0";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MonitorMode {
    #[default]
    Direct,
    Socks5,
}
impl MonitorMode {
    fn as_str(self) -> &'static str { match self { Self::Direct => "direct", Self::Socks5 => "socks5" } }
    fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "direct" => Ok(Self::Direct),
            "socks5" => Ok(Self::Socks5),
            _ => Err("Поддерживаются только режимы Direct и SOCKS5.".into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorTarget {
    pub id: String,
    pub name: String,
    pub host: String,
    pub path: String,
    pub port: u16,
    pub group_name: String,
    pub enabled: bool,
    pub built_in: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorStage {
    pub status: String,
    pub elapsed_ms: Option<u64>,
    pub detail: String,
}
impl MonitorStage {
    fn ok(ms: u64, detail: impl Into<String>) -> Self { Self { status: "ok".into(), elapsed_ms: Some(ms), detail: detail.into() } }
    fn fail(ms: Option<u64>, detail: impl Into<String>) -> Self { Self { status: "fail".into(), elapsed_ms: ms, detail: detail.into() } }
    fn timeout(detail: impl Into<String>) -> Self { Self { status: "timeout".into(), elapsed_ms: None, detail: detail.into() } }
    fn skipped(detail: impl Into<String>) -> Self { Self { status: "skipped".into(), elapsed_ms: None, detail: detail.into() } }
    fn unsupported(detail: impl Into<String>) -> Self { Self { status: "unsupported".into(), elapsed_ms: None, detail: detail.into() } }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorResult {
    pub target_id: String,
    pub target_name: String,
    pub host: String,
    pub group_name: String,
    pub mode: MonitorMode,
    pub checked_at_ms: u64,
    pub overall_status: String,
    pub dns: MonitorStage,
    pub tcp: MonitorStage,
    pub proxy_connect: MonitorStage,
    pub tls: MonitorStage,
    pub http: MonitorStage,
    pub icmp: MonitorStage,
    pub resolved_ip: Option<String>,
    pub ip_family: Option<String>,
    pub tls_version: Option<String>,
    pub alpn: Option<String>,
    pub certificate_sha256: Option<String>,
    pub http_status: Option<u16>,
    pub proxy_profile_name: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct NetworkMonitorSnapshot {
    pub running: bool,
    pub mode: MonitorMode,
    pub proxy_profile_id: Option<String>,
    pub proxy_profile_name: Option<String>,
    pub interval_seconds: u64,
    pub targets: Vec<MonitorTarget>,
    pub results: Vec<MonitorResult>,
    pub last_cycle_ms: Option<u64>,
}
#[derive(Debug, Clone, Serialize)]
pub struct MonitorExportResult { pub path: String, pub records: usize, pub format: String }

#[derive(Default)]
pub struct NetworkMonitorState {
    inner: Arc<Mutex<MonitorRuntime>>,
    cycle_lock: Arc<Mutex<()>>,
}
#[derive(Default)]
struct MonitorRuntime {
    running: bool,
    mode: MonitorMode,
    proxy_profile_id: Option<String>,
    proxy_profile_name: Option<String>,
    task: Option<tokio::task::JoinHandle<()>>,
}
struct PipelineResult {
    dns: MonitorStage, tcp: MonitorStage, proxy_connect: MonitorStage,
    tls: MonitorStage, http: MonitorStage,
    resolved_ip: Option<String>, ip_family: Option<String>,
    tls_version: Option<String>, alpn: Option<String>,
    certificate_sha256: Option<String>, http_status: Option<u16>,
    overall_status: String,
}
fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }

fn monitor_directory(app: &AppHandle) -> Result<PathBuf, String> {
    let directory = app.path().app_local_data_dir()
        .map_err(|error| format!("Не удалось определить локальную папку данных: {error}"))?
        .join("network-monitor");
    fs::create_dir_all(&directory).map_err(|error| format!("Не удалось создать папку Network Monitor: {error}"))?;
    Ok(directory)
}
fn open_database(app: &AppHandle) -> Result<Connection, String> {
    let connection = Connection::open(monitor_directory(app)?.join("monitor.db"))
        .map_err(|error| format!("Не удалось открыть локальную базу Network Monitor: {error}"))?;
    connection.pragma_update(None, "journal_mode", "WAL").map_err(|error| error.to_string())?;
    connection.pragma_update(None, "synchronous", "NORMAL").map_err(|error| error.to_string())?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS targets (
            id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, host TEXT NOT NULL,
            path TEXT NOT NULL, port INTEGER NOT NULL, group_name TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1, built_in INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS samples (
            id INTEGER PRIMARY KEY AUTOINCREMENT, target_id TEXT NOT NULL,
            checked_at_ms INTEGER NOT NULL, mode TEXT NOT NULL,
            overall_status TEXT NOT NULL, result_json TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_monitor_samples_time ON samples(checked_at_ms);
        CREATE INDEX IF NOT EXISTS idx_monitor_samples_target_mode ON samples(target_id, mode, checked_at_ms DESC);"
    ).map_err(|error| format!("Не удалось подготовить SQLite: {error}"))?;
    let count: i64 = connection.query_row("SELECT COUNT(*) FROM targets", [], |row| row.get(0))
        .map_err(|error| error.to_string())?;
    if count == 0 {
        for target in default_targets() {
            connection.execute(
                "INSERT OR IGNORE INTO targets (id,name,host,path,port,group_name,enabled,built_in) VALUES (?1,?2,?3,?4,?5,?6,1,1)",
                params![target.id, target.name, target.host, target.path, target.port, target.group_name],
            ).map_err(|error| error.to_string())?;
        }
    }
    let cutoff = now_ms().saturating_sub(RETENTION_DAYS * 24 * 60 * 60 * 1000);
    let _ = connection.execute("DELETE FROM samples WHERE checked_at_ms < ?1", params![cutoff]);
    Ok(connection)
}
fn default_targets() -> Vec<MonitorTarget> {
    let entries = [
        ("youtube-main", "YouTube", "youtube.com", "Видео"),
        ("youtube-www", "YouTube Web", "www.youtube.com", "Видео"),
        ("youtube-api", "YouTube API", "youtubei.googleapis.com", "Видео"),
        ("youtube-images", "YouTube Images", "i.ytimg.com", "Видео"),
        ("discord-main", "Discord", "discord.com", "Общение"),
        ("discord-gateway", "Discord Gateway", "gateway.discord.gg", "Общение"),
        ("discord-cdn", "Discord CDN", "cdn.discordapp.com", "Общение"),
        ("discord-invite", "Discord Invite", "discord.gg", "Общение"),
        ("telegram-main", "Telegram", "telegram.org", "Мессенджеры"),
        ("telegram-api", "Telegram API", "api.telegram.org", "Мессенджеры"),
        ("telegram-web", "Telegram Web", "web.telegram.org", "Мессенджеры"),
        ("telegram-link", "t.me", "t.me", "Мессенджеры"),
        ("control-example", "Example", "example.com", "Контрольные"),
        ("control-cloudflare", "Cloudflare", "www.cloudflare.com", "Контрольные"),
        ("control-google", "Google", "www.google.com", "Контрольные"),
    ];
    entries.into_iter().map(|(id, name, host, group_name)| MonitorTarget {
        id: id.into(), name: name.into(), host: host.into(), path: "/".into(),
        port: 443, group_name: group_name.into(), enabled: true, built_in: true,
    }).collect()
}
fn load_targets_from_db(app: &AppHandle) -> Result<Vec<MonitorTarget>, String> {
    let connection = open_database(app)?;
    let mut statement = connection.prepare("SELECT id,name,host,path,port,group_name,enabled,built_in FROM targets ORDER BY group_name,name")
        .map_err(|error| error.to_string())?;
    let rows = statement.query_map([], |row| Ok(MonitorTarget {
        id: row.get(0)?, name: row.get(1)?, host: row.get(2)?, path: row.get(3)?,
        port: row.get(4)?, group_name: row.get(5)?, enabled: row.get::<_, i64>(6)? != 0,
        built_in: row.get::<_, i64>(7)? != 0,
    })).map_err(|error| error.to_string())?;
    rows.map(|row| row.map_err(|error| error.to_string())).collect()
}
fn load_latest_results_from_db(app: &AppHandle, mode: MonitorMode) -> Result<Vec<MonitorResult>, String> {
    let connection = open_database(app)?;
    let mut statement = connection.prepare("SELECT result_json FROM samples WHERE mode=?1 ORDER BY checked_at_ms DESC LIMIT 5000")
        .map_err(|error| error.to_string())?;
    let rows = statement.query_map(params![mode.as_str()], |row| row.get::<_, String>(0))
        .map_err(|error| error.to_string())?;
    let mut latest = HashMap::<String, MonitorResult>::new();
    for row in rows {
        let result: MonitorResult = serde_json::from_str(&row.map_err(|error| error.to_string())?)
            .map_err(|error| format!("Не удалось прочитать результат мониторинга: {error}"))?;
        latest.entry(result.target_id.clone()).or_insert(result);
    }
    let mut results: Vec<_> = latest.into_values().collect();
    results.sort_by(|a, b| a.group_name.cmp(&b.group_name).then_with(|| a.target_name.cmp(&b.target_name)));
    Ok(results)
}
fn save_results_to_db(app: &AppHandle, results: &[MonitorResult]) -> Result<(), String> {
    if results.is_empty() { return Ok(()); }
    let mut connection = open_database(app)?;
    let transaction = connection.transaction().map_err(|error| error.to_string())?;
    for result in results {
        let json = serde_json::to_string(result).map_err(|error| error.to_string())?;
        transaction.execute(
            "INSERT INTO samples (target_id,checked_at_ms,mode,overall_status,result_json) VALUES (?1,?2,?3,?4,?5)",
            params![result.target_id, result.checked_at_ms, result.mode.as_str(), result.overall_status, json],
        ).map_err(|error| format!("Не удалось сохранить результат проверки: {error}"))?;
    }
    transaction.commit().map_err(|error| format!("Не удалось завершить транзакцию SQLite: {error}"))?;
    Ok(())
}
fn set_target_enabled_in_db(app: &AppHandle, target_id: &str, enabled: bool) -> Result<(), String> {
    let connection = open_database(app)?;
    let changed = connection.execute("UPDATE targets SET enabled=?1 WHERE id=?2", params![if enabled { 1 } else { 0 }, target_id])
        .map_err(|error| error.to_string())?;
    if changed == 0 { return Err("Цель мониторинга не найдена.".into()); }
    Ok(())
}
fn remove_target_from_db(app: &AppHandle, target_id: &str) -> Result<(), String> {
    let connection = open_database(app)?;
    let built_in: Option<i64> = connection.query_row("SELECT built_in FROM targets WHERE id=?1", params![target_id], |row| row.get(0))
        .optional().map_err(|error| error.to_string())?;
    match built_in {
        None => return Err("Цель мониторинга не найдена.".into()),
        Some(1) => return Err("Встроенные цели нельзя удалить. Их можно отключить.".into()),
        _ => {}
    }
    connection.execute("DELETE FROM targets WHERE id=?1", params![target_id]).map_err(|error| error.to_string())?;
    Ok(())
}
fn add_target_to_db(app: &AppHandle, target: &MonitorTarget) -> Result<(), String> {
    let connection = open_database(app)?;
    let exists: i64 = connection.query_row("SELECT COUNT(*) FROM targets WHERE host=?1 AND port=?2", params![target.host, target.port], |row| row.get(0))
        .map_err(|error| error.to_string())?;
    if exists > 0 { return Err("Этот домен уже есть в списке мониторинга.".into()); }
    connection.execute(
        "INSERT INTO targets (id,name,host,path,port,group_name,enabled,built_in) VALUES (?1,?2,?3,?4,?5,?6,1,0)",
        params![target.id, target.name, target.host, target.path, target.port, target.group_name],
    ).map_err(|error| format!("Не удалось добавить цель: {error}"))?;
    Ok(())
}
fn load_results_for_export(app: &AppHandle, since_ms: u64, until_ms: u64) -> Result<Vec<MonitorResult>, String> {
    let connection = open_database(app)?;
    let mut statement = connection.prepare("SELECT result_json FROM samples WHERE checked_at_ms >= ?1 AND checked_at_ms <= ?2 ORDER BY checked_at_ms ASC")
        .map_err(|error| error.to_string())?;
    let rows = statement.query_map(params![since_ms, until_ms], |row| row.get::<_, String>(0)).map_err(|error| error.to_string())?;
    let mut results = Vec::new();
    for row in rows {
        results.push(serde_json::from_str(&row.map_err(|error| error.to_string())?).map_err(|error| error.to_string())?);
    }
    Ok(results)
}
fn csv_escape(value: &str) -> String { format!("\"{}\"", value.replace('"', "\"\"")) }
fn results_to_csv(results: &[MonitorResult]) -> String {
    let mut csv = String::from("checked_at_ms,target_name,host,group_name,mode,overall_status,resolved_ip,ip_family,dns_status,dns_ms,dns_detail,tcp_status,tcp_ms,tcp_detail,proxy_connect_status,proxy_connect_ms,proxy_connect_detail,tls_status,tls_ms,tls_version,alpn,certificate_sha256,http_status,http_ms,http_detail,icmp_status,icmp_ms,icmp_detail,proxy_profile_name\n");
    for r in results {
        let values = vec![
            r.checked_at_ms.to_string(), r.target_name.clone(), r.host.clone(), r.group_name.clone(),
            r.mode.as_str().to_string(), r.overall_status.clone(), r.resolved_ip.clone().unwrap_or_default(),
            r.ip_family.clone().unwrap_or_default(), r.dns.status.clone(), r.dns.elapsed_ms.map(|v| v.to_string()).unwrap_or_default(),
            r.dns.detail.clone(), r.tcp.status.clone(), r.tcp.elapsed_ms.map(|v| v.to_string()).unwrap_or_default(),
            r.tcp.detail.clone(), r.proxy_connect.status.clone(), r.proxy_connect.elapsed_ms.map(|v| v.to_string()).unwrap_or_default(),
            r.proxy_connect.detail.clone(), r.tls.status.clone(), r.tls.elapsed_ms.map(|v| v.to_string()).unwrap_or_default(),
            r.tls_version.clone().unwrap_or_default(), r.alpn.clone().unwrap_or_default(),
            r.certificate_sha256.clone().unwrap_or_default(), r.http_status.map(|v| v.to_string()).unwrap_or_default(),
            r.http.elapsed_ms.map(|v| v.to_string()).unwrap_or_default(), r.http.detail.clone(),
            r.icmp.status.clone(), r.icmp.elapsed_ms.map(|v| v.to_string()).unwrap_or_default(),
            r.icmp.detail.clone(), r.proxy_profile_name.clone().unwrap_or_default(),
        ];
        csv.push_str(&values.iter().map(|value| csv_escape(value)).collect::<Vec<_>>().join(","));
        csv.push('\n');
    }
    csv
}
fn export_results(app: &AppHandle, format: &str, results: &[MonitorResult]) -> Result<MonitorExportResult, String> {
    let directory = monitor_directory(app)?.join("exports");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let stamp = now_ms();
    let json = serde_json::to_string_pretty(results).map_err(|error| error.to_string())?;
    let csv = results_to_csv(results);
    let extension = match format { "csv" => "csv", "json" => "json", "zip" => "zip", _ => return Err("Формат экспорта должен быть CSV, JSON или ZIP.".into()) };
    let path = directory.join(format!("rnmd-network-monitor-{stamp}.{extension}"));
    match format {
        "csv" => fs::write(&path, csv.as_bytes()).map_err(|error| error.to_string())?,
        "json" => fs::write(&path, json.as_bytes()).map_err(|error| error.to_string())?,
        "zip" => {
            let file = File::create(&path).map_err(|error| error.to_string())?;
            let mut archive = ZipWriter::new(file);
            archive.start_file("results.json", SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).map_err(|error| error.to_string())?;
            archive.write_all(json.as_bytes()).map_err(|error| error.to_string())?;
            archive.start_file("results.csv", SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).map_err(|error| error.to_string())?;
            archive.write_all(csv.as_bytes()).map_err(|error| error.to_string())?;
            let summary = format!("RNMD Network Monitor export\nGenerated at: {stamp}\nRecords: {}\nRetention: {} days\n", results.len(), RETENTION_DAYS);
            archive.start_file("summary.txt", SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).map_err(|error| error.to_string())?;
            archive.write_all(summary.as_bytes()).map_err(|error| error.to_string())?;
            archive.finish().map_err(|error| error.to_string())?;
        }
        _ => unreachable!(),
    }
    Ok(MonitorExportResult { path: path.to_string_lossy().to_string(), records: results.len(), format: extension.into() })
}
fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast()
                || a == 0 || (a == 100 && (64..=127).contains(&b)) || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 0 && c == 2) || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51 && c == 100) || (a == 203 && b == 0 && c == 113) || a >= 224)
        }
        IpAddr::V6(ip) => {
            let octets = ip.octets();
            if octets[..10] == [0u8; 10] && octets[10] == 0xff && octets[11] == 0xff {
                return is_public_ip(IpAddr::V4(Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15])));
            }
            let segments = ip.segments();
            let first = segments[0];
            !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || ip.is_unicast_link_local()
                || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfec0
                || (segments[0] == 0x2001 && segments[1] == 0x0db8))
        }
    }
}
fn validate_target_input(name: &str, input: &str) -> Result<MonitorTarget, String> {
    let raw = input.trim();
    if raw.is_empty() || raw.len() > 512 { return Err("Укажи домен или HTTPS URL длиной до 512 символов.".into()); }
    let candidate = if raw.contains("://") { raw.to_string() } else { format!("https://{raw}") };
    let parsed = url::Url::parse(&candidate).map_err(|error| format!("Некорректный адрес: {error}"))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Поддерживаются только HTTPS-адреса без логина и пароля.".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() { return Err("Query-параметры и fragment не поддерживаются.".into()); }
    let host = parsed.host_str().ok_or("В адресе отсутствует домен.")?.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") { return Err("Локальные имена и локальные сети не разрешены.".into()); }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public_ip(ip) { return Err("Частные, loopback и служебные IP-адреса запрещены.".into()); }
    }
    let port = parsed.port().unwrap_or(443);
    if port == 0 { return Err("Некорректный порт.".into()); }
    let path = if parsed.path().is_empty() { "/".to_string() } else { parsed.path().to_string() };
    let label = if name.trim().is_empty() { host.clone() } else { name.trim().chars().take(48).collect() };
    let mut random = [0u8; 6];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut random);
    let id = format!("custom-{}-{}", now_ms(), random.iter().map(|b| format!("{b:02x}")).collect::<String>());
    Ok(MonitorTarget { id, name: label, host, path, port, group_name: "Пользовательские".into(), enabled: true, built_in: false })
}
fn stage_skip(detail: &str) -> MonitorStage { MonitorStage::skipped(detail.to_string()) }
fn choose_public_address(addresses: Vec<SocketAddr>) -> Option<SocketAddr> {
    let mut unique = HashSet::new();
    let mut public: Vec<_> = addresses.into_iter().filter(|address| is_public_ip(address.ip())).filter(|address| unique.insert(*address)).collect();
    public.sort_by_key(|address| if address.is_ipv4() { 0 } else { 1 });
    public.into_iter().next()
}
fn tls_connector() -> TlsConnector {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut config = ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Arc::new(config)
    }).clone();
    TlsConnector::from(config)
}
async fn probe_icmp(host: &str, port: u16) -> MonitorStage {
    let dns = match timeout(DNS_TIMEOUT, lookup_host((host, port))).await {
        Ok(Ok(addresses)) => addresses.collect::<Vec<_>>(),
        Ok(Err(error)) => return MonitorStage::skipped(format!("ICMP skipped because DNS lookup failed: {error}")),
        Err(_) => return MonitorStage::skipped("ICMP skipped because DNS lookup timed out."),
    };
    let Some(destination) = choose_public_address(dns) else {
        return MonitorStage::skipped("ICMP skipped: no public destination address was resolved.");
    };
    let ping_target = destination.ip().to_string();
    let started = Instant::now();
    #[cfg(windows)]
    let mut command = Command::new("ping.exe");
    #[cfg(not(windows))]
    let mut command = Command::new("ping");
    #[cfg(windows)]
    command.args(["-n", "1", "-w", "1000", &ping_target]);
    #[cfg(not(windows))]
    command.args(["-c", "1", "-W", "1", &ping_target]);
    command.kill_on_drop(true);
    match timeout(ICMP_TIMEOUT + Duration::from_millis(250), command.output()).await {
        Ok(Ok(output)) if output.status.success() => MonitorStage::ok(started.elapsed().as_millis() as u64, "Получен ICMP Echo Reply."),
        Ok(Ok(_)) => MonitorStage::fail(Some(started.elapsed().as_millis() as u64), "ICMP-ответ не получен. Это не означает, что HTTPS-сайт недоступен."),
        Ok(Err(error)) => MonitorStage::unsupported(format!("Не удалось запустить системный ping: {error}")),
        Err(_) => MonitorStage::timeout("ICMP-проверка превысила таймаут."),
    }
}
async fn socks5_connect(
    mut stream: TcpStream, profile: &crate::profiles::ProxyProfile, destination: IpAddr, port: u16,
) -> Result<TcpStream, String> {
    let methods: &[u8] = if profile.username.is_empty() { &[0x00] } else { &[0x00, 0x02] };
    let mut greeting = vec![0x05, methods.len() as u8]; greeting.extend_from_slice(methods);
    stream.write_all(&greeting).await.map_err(|error| format!("SOCKS5 greeting write failed: {error}"))?;
    let mut selected = [0u8; 2];
    stream.read_exact(&mut selected).await.map_err(|error| format!("SOCKS5 greeting response failed: {error}"))?;
    if selected[0] != 0x05 || selected[1] == 0xff { return Err("SOCKS5 proxy rejected the available authentication methods.".into()); }
    match selected[1] {
        0x00 => {}
        0x02 => {
            if profile.username.is_empty() || profile.username.len() > 255 || profile.password.len() > 255 {
                return Err("SOCKS5 proxy requires credentials that are not configured.".into());
            }
            let mut auth = vec![0x01, profile.username.len() as u8]; auth.extend_from_slice(profile.username.as_bytes());
            auth.push(profile.password.len() as u8); auth.extend_from_slice(profile.password.as_bytes());
            stream.write_all(&auth).await.map_err(|error| format!("SOCKS5 auth write failed: {error}"))?;
            let mut response = [0u8; 2];
            stream.read_exact(&mut response).await.map_err(|error| format!("SOCKS5 auth response failed: {error}"))?;
            if response[0] != 0x01 || response[1] != 0x00 { return Err("SOCKS5 authentication failed. Check the saved profile credentials.".into()); }
        }
        value => return Err(format!("SOCKS5 selected unsupported auth method {value}.")),
    }
    let mut request = vec![0x05, 0x01, 0x00];
    match destination {
        IpAddr::V4(ip) => { request.push(0x01); request.extend_from_slice(&ip.octets()); }
        IpAddr::V6(ip) => { request.push(0x04); for segment in ip.segments() { request.extend_from_slice(&segment.to_be_bytes()); } }
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).await.map_err(|error| format!("SOCKS5 CONNECT write failed: {error}"))?;
    let mut response = [0u8; 4];
    stream.read_exact(&mut response).await.map_err(|error| format!("SOCKS5 CONNECT response failed: {error}"))?;
    if response[0] != 0x05 || response[1] != 0x00 { return Err(format!("SOCKS5 CONNECT rejected with reply code {}.", response[1])); }
    let address_length = match response[3] {
        0x01 => 4usize, 0x04 => 16usize,
        0x03 => { let mut length = [0u8; 1]; stream.read_exact(&mut length).await.map_err(|error| error.to_string())?; length[0] as usize }
        value => return Err(format!("SOCKS5 returned unknown address type {value}.")),
    };
    let mut bound = vec![0u8; address_length + 2];
    stream.read_exact(&mut bound).await.map_err(|error| format!("SOCKS5 bound address read failed: {error}"))?;
    Ok(stream)
}
async fn probe_pipeline(target: &MonitorTarget, mode: MonitorMode, profile: Option<&crate::profiles::ProxyProfile>) -> PipelineResult {
    let dns_started = Instant::now();
    let lookup = timeout(DNS_TIMEOUT, lookup_host((target.host.as_str(), target.port))).await;
    let addresses: Vec<SocketAddr> = match lookup {
        Ok(Ok(iter)) => iter.collect(),
        Ok(Err(error)) => return failed_pipeline(MonitorStage::fail(Some(dns_started.elapsed().as_millis() as u64), format!("DNS lookup failed: {error}")), "DNS_FAIL"),
        Err(_) => return failed_pipeline(MonitorStage::timeout("DNS lookup timed out."), "DNS_FAIL"),
    };
    let Some(destination) = choose_public_address(addresses) else {
        return failed_pipeline(MonitorStage::fail(Some(dns_started.elapsed().as_millis() as u64), "DNS не вернул публичный IPv4/IPv6 адрес. Непубличные адреса не проверяются."), "DNS_FAIL");
    };
    let dns = MonitorStage::ok(dns_started.elapsed().as_millis() as u64, format!("Разрешено в {} ({})", destination.ip(), if destination.is_ipv4() { "IPv4" } else { "IPv6" }));
    let tcp_started = Instant::now();
    let (stream, tcp_stage, proxy_stage) = match mode {
        MonitorMode::Direct => {
            match timeout(TCP_TIMEOUT, TcpStream::connect(destination)).await {
                Ok(Ok(stream)) => (stream, MonitorStage::ok(tcp_started.elapsed().as_millis() as u64, format!("TCP connected to {destination}")), stage_skip("Direct mode does not use a proxy.")),
                Ok(Err(error)) => return failed_pipeline_after_dns(dns, MonitorStage::fail(Some(tcp_started.elapsed().as_millis() as u64), format!("TCP connect failed: {error}")), stage_skip("Direct mode does not use a proxy."), "TCP_FAIL", Some(destination)),
                Err(_) => return failed_pipeline_after_dns(dns, MonitorStage::timeout("TCP connect timed out."), stage_skip("Direct mode does not use a proxy."), "TCP_FAIL", Some(destination)),
            }
        }
        MonitorMode::Socks5 => {
            let Some(profile) = profile else {
                return failed_pipeline_after_dns(dns, stage_skip("SOCKS5 profile is not selected."), MonitorStage::fail(None, "Не выбран SOCKS5-профиль."), "PROXY_FAIL", Some(destination));
            };
            let proxy_stream = match timeout(TCP_TIMEOUT, TcpStream::connect((profile.host.as_str(), profile.port))).await {
                Ok(Ok(stream)) => stream,
                Ok(Err(error)) => return failed_pipeline_after_dns(dns, MonitorStage::fail(Some(tcp_started.elapsed().as_millis() as u64), format!("TCP to SOCKS5 proxy failed: {error}")), stage_skip("SOCKS5 server was not reached."), "PROXY_FAIL", Some(destination)),
                Err(_) => return failed_pipeline_after_dns(dns, MonitorStage::timeout("TCP connect to SOCKS5 proxy timed out."), stage_skip("SOCKS5 server was not reached."), "PROXY_FAIL", Some(destination)),
            };
            let tcp_stage = MonitorStage::ok(tcp_started.elapsed().as_millis() as u64, format!("TCP connection to SOCKS5 endpoint {}:{}", profile.host, profile.port));
            let proxy_started = Instant::now();
            match timeout(PROXY_CONNECT_TIMEOUT, socks5_connect(proxy_stream, profile, destination.ip(), target.port)).await {
                Ok(Ok(stream)) => (stream, tcp_stage, MonitorStage::ok(proxy_started.elapsed().as_millis() as u64, format!("SOCKS5 tunnel established to {}", destination.ip()))),
                Ok(Err(error)) => return failed_pipeline_after_dns(dns, tcp_stage, MonitorStage::fail(Some(proxy_started.elapsed().as_millis() as u64), error), "PROXY_FAIL", Some(destination)),
                Err(_) => return failed_pipeline_after_dns(dns, tcp_stage, MonitorStage::timeout("SOCKS5 CONNECT timed out."), "PROXY_FAIL", Some(destination)),
            }
        }
    };
    let tls_started = Instant::now();
    let server_name = match ServerName::try_from(target.host.clone()) {
        Ok(name) => name,
        Err(error) => return failed_pipeline_after_dns(dns, tcp_stage, proxy_stage, "TLS_FAIL", Some(destination))
            .with_tls_error(format!("Invalid TLS server name: {error}")),
    };
    let tls_stream = match timeout(TLS_TIMEOUT, tls_connector().connect(server_name, stream)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => return failed_pipeline_after_dns(dns, tcp_stage, proxy_stage, "TLS_FAIL", Some(destination))
            .with_tls_error(format!("TLS handshake failed: {error}")),
        Err(_) => return failed_pipeline_after_dns(dns, tcp_stage, proxy_stage, "TLS_FAIL", Some(destination))
            .with_tls_error("TLS handshake timed out.".into()),
    };
    let connection = tls_stream.get_ref().1;
    let tls_version = connection.protocol_version().map(|value| format!("{value:?}"));
    let alpn = connection.alpn_protocol().map(|value| String::from_utf8_lossy(value).to_string());
    let certificate_sha256 = connection.peer_certificates().and_then(|certificates| certificates.first())
        .map(|certificate| format!("{:x}", Sha256::digest(certificate.as_ref())));
    let tls = MonitorStage::ok(tls_started.elapsed().as_millis() as u64, format!(
        "{} · ALPN {} · certificate {}",
        tls_version.as_deref().unwrap_or("TLS version unknown"),
        alpn.as_deref().unwrap_or("none"),
        if certificate_sha256.is_some() { "present" } else { "not reported" }
    ));
    let http_started = Instant::now();
    let request = format!("GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nRange: bytes=0-0\r\nConnection: close\r\n\r\n", target.path, target.host, USER_AGENT);
    let http_result = timeout(HTTP_TIMEOUT, async {
        let mut tls_stream = tls_stream;
        tls_stream.write_all(request.as_bytes()).await.map_err(|error| error.to_string())?;
        let mut reader = tokio::io::BufReader::new(tls_stream);
        let mut status_line = String::new();
        let count = reader.read_line(&mut status_line).await.map_err(|error| error.to_string())?;
        if count == 0 { return Err("Server closed the TLS connection before an HTTP status line.".to_string()); }
        let status = status_line.split_whitespace().nth(1).and_then(|value| value.parse::<u16>().ok())
            .ok_or_else(|| format!("Unrecognized HTTP status line: {}", status_line.trim()))?;
        Ok::<(u16, String), String>((status, status_line.trim().to_string()))
    }).await;
    let (http, http_status, overall_status) = match http_result {
        Ok(Ok((status, status_line))) => {
            let overall = if status >= 500 { "DEGRADED" } else if (100..500).contains(&status) { "ONLINE" } else { "HTTP_FAIL" };
            (MonitorStage::ok(http_started.elapsed().as_millis() as u64, status_line), Some(status), overall.to_string())
        }
        Ok(Err(error)) => (MonitorStage::fail(Some(http_started.elapsed().as_millis() as u64), error), None, "HTTP_FAIL".into()),
        Err(_) => (MonitorStage::timeout("HTTPS request timed out."), None, "TIMEOUT".into()),
    };
    PipelineResult {
        dns, tcp: tcp_stage, proxy_connect: proxy_stage, tls, http,
        resolved_ip: Some(destination.ip().to_string()),
        ip_family: Some(if destination.is_ipv4() { "IPv4" } else { "IPv6" }.into()),
        tls_version, alpn, certificate_sha256, http_status, overall_status,
    }
}
impl PipelineResult {
    fn with_tls_error(mut self, detail: String) -> Self {
        self.tls = MonitorStage::fail(None, detail);
        self.http = stage_skip("TLS handshake did not complete.");
        self.overall_status = "TLS_FAIL".into();
        self
    }
}
fn failed_pipeline(dns: MonitorStage, status: &str) -> PipelineResult {
    PipelineResult {
        dns, tcp: stage_skip("DNS stage did not complete."), proxy_connect: stage_skip("TCP stage did not complete."),
        tls: stage_skip("TCP stage did not complete."), http: stage_skip("TLS stage did not complete."),
        resolved_ip: None, ip_family: None, tls_version: None, alpn: None,
        certificate_sha256: None, http_status: None, overall_status: status.into(),
    }
}
fn failed_pipeline_after_dns(dns: MonitorStage, tcp: MonitorStage, proxy_connect: MonitorStage, status: &str, destination: Option<SocketAddr>) -> PipelineResult {
    PipelineResult {
        dns, tcp, proxy_connect, tls: stage_skip("Connection stage did not complete."),
        http: stage_skip("TLS stage did not complete."),
        resolved_ip: destination.map(|value| value.ip().to_string()),
        ip_family: destination.map(|value| if value.is_ipv4() { "IPv4" } else { "IPv6" }.into()),
        tls_version: None, alpn: None, certificate_sha256: None, http_status: None, overall_status: status.into(),
    }
}
async fn probe_target(target: MonitorTarget, mode: MonitorMode, profile: Option<crate::profiles::ProxyProfile>) -> MonitorResult {
    let (icmp, pipeline) = match mode {
        MonitorMode::Direct => {
            let (icmp, pipeline) = tokio::join!(probe_icmp(&target.host, target.port), probe_pipeline(&target, mode, profile.as_ref()));
            (icmp, pipeline)
        }
        MonitorMode::Socks5 => (
            MonitorStage::unsupported("ICMP не проходит через SOCKS5. Проверяется TCP/TLS/HTTPS через прокси."),
            probe_pipeline(&target, mode, profile.as_ref()).await,
        ),
    };
    MonitorResult {
        target_id: target.id, target_name: target.name, host: target.host, group_name: target.group_name,
        mode, checked_at_ms: now_ms(), overall_status: pipeline.overall_status,
        dns: pipeline.dns, tcp: pipeline.tcp, proxy_connect: pipeline.proxy_connect, tls: pipeline.tls,
        http: pipeline.http, icmp, resolved_ip: pipeline.resolved_ip, ip_family: pipeline.ip_family,
        tls_version: pipeline.tls_version, alpn: pipeline.alpn, certificate_sha256: pipeline.certificate_sha256,
        http_status: pipeline.http_status, proxy_profile_name: profile.map(|value| value.name),
    }
}
async fn run_cycle(app: &AppHandle, mode: MonitorMode, profile: Option<crate::profiles::ProxyProfile>) -> Result<Vec<MonitorResult>, String> {
    let app_for_targets = app.clone();
    let targets = tokio::task::spawn_blocking(move || load_targets_from_db(&app_for_targets))
        .await.map_err(|error| format!("Target loader task failed: {error}"))??;
    let semaphore = Arc::new(Semaphore::new(MAX_PARALLEL_PROBES));
    let mut tasks = FuturesUnordered::new();
    for target in targets.into_iter().filter(|target| target.enabled) {
        let semaphore = semaphore.clone();
        let profile = profile.clone();
        tasks.push(async move {
            let permit = semaphore.acquire_owned().await.map_err(|error| error.to_string())?;
            let result = probe_target(target, mode, profile).await;
            drop(permit);
            Ok::<MonitorResult, String>(result)
        });
    }
    let mut results = Vec::new();
    while let Some(result) = tasks.next().await { results.push(result?); }
    results.sort_by(|a, b| a.group_name.cmp(&b.group_name).then_with(|| a.target_name.cmp(&b.target_name)));
    let app_for_save = app.clone();
    let save_results = results.clone();
    tokio::task::spawn_blocking(move || save_results_to_db(&app_for_save, &save_results))
        .await.map_err(|error| format!("Monitor storage task failed: {error}"))??;
    Ok(results)
}
async fn load_snapshot(app: &AppHandle, running: bool, mode: MonitorMode, proxy_profile_id: Option<String>, proxy_profile_name: Option<String>) -> Result<NetworkMonitorSnapshot, String> {
    let app_for_load = app.clone();
    let (targets, results) = tokio::task::spawn_blocking(move || {
        Ok::<_, String>((load_targets_from_db(&app_for_load)?, load_latest_results_from_db(&app_for_load, mode)?))
    }).await.map_err(|error| error.to_string())??;
    let last_cycle_ms = results.iter().map(|result| result.checked_at_ms).max();
    Ok(NetworkMonitorSnapshot {
        running, mode, proxy_profile_id, proxy_profile_name,
        interval_seconds: MONITOR_INTERVAL.as_secs(), targets, results, last_cycle_ms,
    })
}
fn resolve_socks5_profile(app: &AppHandle, profile_id: Option<&str>) -> Result<crate::profiles::ProxyProfile, String> {
    let snapshot = crate::profiles::profiles_load(app.clone())?;
    let id = profile_id.map(str::to_string).or(snapshot.selected_id)
        .ok_or_else(|| "Для режима SOCKS5 выбери сохранённый SOCKS5-профиль в TGU.".to_string())?;
    let profile = snapshot.profiles.into_iter().find(|profile| profile.id == id)
        .ok_or_else(|| "Выбранный прокси-профиль не найден.".to_string())?;
    if !matches!(profile.protocol.to_ascii_lowercase().as_str(), "socks5" | "socks") {
        return Err("Proxy Mode поддерживает только SOCKS5. Локальный MTProto endpoint TGU предназначен для Telegram.".into());
    }
    profile.validate()?;
    Ok(profile)
}
async fn ensure_database(app: &AppHandle) -> Result<(), String> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || open_database(&app).map(|_| ())).await.map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn network_monitor_status(app: AppHandle, state: State<'_, NetworkMonitorState>) -> Result<NetworkMonitorSnapshot, String> {
    ensure_database(&app).await?;
    let mut runtime = state.inner.lock().await;
    if runtime.task.as_ref().is_some_and(|task| task.is_finished()) { runtime.running = false; runtime.task = None; }
    let running = runtime.running; let mode = runtime.mode;
    let profile_id = runtime.proxy_profile_id.clone(); let profile_name = runtime.proxy_profile_name.clone();
    drop(runtime);
    load_snapshot(&app, running, mode, profile_id, profile_name).await
}
#[tauri::command]
pub async fn network_monitor_start(app: AppHandle, state: State<'_, NetworkMonitorState>, mode: String, proxy_profile_id: Option<String>) -> Result<NetworkMonitorSnapshot, String> {
    ensure_database(&app).await?;
    let mode = MonitorMode::parse(&mode)?;
    let profile = if mode == MonitorMode::Socks5 { Some(resolve_socks5_profile(&app, proxy_profile_id.as_deref())?) } else { None };
    let profile_id = profile.as_ref().map(|value| value.id.clone());
    let profile_name = profile.as_ref().map(|value| value.name.clone());
    let mut runtime = state.inner.lock().await;
    if let Some(task) = runtime.task.take() { task.abort(); }
    runtime.running = true; runtime.mode = mode;
    runtime.proxy_profile_id = profile_id.clone(); runtime.proxy_profile_name = profile_name.clone();
    let app_for_task = app.clone();
    let inner = state.inner.clone();
    let cycle_lock = state.cycle_lock.clone();
    let task_profile = profile.clone();
    let task = tokio::spawn(async move {
        let mut ticker = interval(MONITOR_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if !inner.lock().await.running { break; }
            let _cycle_guard = cycle_lock.lock().await;
            match run_cycle(&app_for_task, mode, task_profile.clone()).await {
                Ok(_) => {
                    let runtime = inner.lock().await;
                    let snapshot = load_snapshot(&app_for_task, runtime.running, runtime.mode, runtime.proxy_profile_id.clone(), runtime.proxy_profile_name.clone()).await;
                    drop(runtime);
                    if let Ok(snapshot) = snapshot { let _ = app_for_task.emit("network-monitor-update", snapshot); }
                }
                Err(error) => { let _ = app_for_task.emit("network-monitor-error", error); }
            }
        }
    });
    runtime.task = Some(task);
    drop(runtime);
    load_snapshot(&app, true, mode, profile_id, profile_name).await
}
#[tauri::command]
pub async fn network_monitor_stop(app: AppHandle, state: State<'_, NetworkMonitorState>) -> Result<NetworkMonitorSnapshot, String> {
    let mut runtime = state.inner.lock().await;
    runtime.running = false;
    if let Some(task) = runtime.task.take() { task.abort(); }
    let mode = runtime.mode; let profile_id = runtime.proxy_profile_id.clone(); let profile_name = runtime.proxy_profile_name.clone();
    drop(runtime);
    load_snapshot(&app, false, mode, profile_id, profile_name).await
}
#[tauri::command]
pub async fn network_monitor_run_once(app: AppHandle, state: State<'_, NetworkMonitorState>, mode: String, proxy_profile_id: Option<String>) -> Result<NetworkMonitorSnapshot, String> {
    ensure_database(&app).await?;
    let mode = MonitorMode::parse(&mode)?;
    let profile = if mode == MonitorMode::Socks5 { Some(resolve_socks5_profile(&app, proxy_profile_id.as_deref())?) } else { None };
    let keep_running = {
        let runtime = state.inner.lock().await;
        runtime.running && runtime.mode == mode
    };
    let _cycle_guard = state.cycle_lock.lock().await;
    run_cycle(&app, mode, profile.clone()).await?;
    let snapshot = load_snapshot(&app, keep_running, mode, profile.as_ref().map(|v| v.id.clone()), profile.as_ref().map(|v| v.name.clone())).await?;
    let _ = app.emit("network-monitor-update", snapshot.clone());
    Ok(snapshot)
}
#[tauri::command]
pub async fn network_monitor_add_target(app: AppHandle, name: String, address: String) -> Result<Vec<MonitorTarget>, String> {
    ensure_database(&app).await?;
    let target = validate_target_input(&name, &address)?;
    let app_for_write = app.clone();
    tokio::task::spawn_blocking(move || add_target_to_db(&app_for_write, &target)).await.map_err(|error| error.to_string())??;
    let app_for_load = app.clone();
    tokio::task::spawn_blocking(move || load_targets_from_db(&app_for_load)).await.map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn network_monitor_set_target_enabled(app: AppHandle, target_id: String, enabled: bool) -> Result<Vec<MonitorTarget>, String> {
    let app_for_write = app.clone(); let id = target_id.clone();
    tokio::task::spawn_blocking(move || set_target_enabled_in_db(&app_for_write, &id, enabled)).await.map_err(|error| error.to_string())??;
    let app_for_load = app.clone();
    tokio::task::spawn_blocking(move || load_targets_from_db(&app_for_load)).await.map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn network_monitor_remove_target(app: AppHandle, target_id: String) -> Result<Vec<MonitorTarget>, String> {
    let app_for_write = app.clone(); let id = target_id.clone();
    tokio::task::spawn_blocking(move || remove_target_from_db(&app_for_write, &id)).await.map_err(|error| error.to_string())??;
    let app_for_load = app.clone();
    tokio::task::spawn_blocking(move || load_targets_from_db(&app_for_load)).await.map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn network_monitor_export(app: AppHandle, format: String, period_days: u32) -> Result<MonitorExportResult, String> {
    ensure_database(&app).await?;
    let until_ms = now_ms(); let days = period_days.clamp(1, RETENTION_DAYS as u32) as u64;
    let since_ms = until_ms.saturating_sub(days * 24 * 60 * 60 * 1000);
    let app_for_load = app.clone();
    let results = tokio::task::spawn_blocking(move || load_results_for_export(&app_for_load, since_ms, until_ms)).await.map_err(|error| error.to_string())??;
    let app_for_export = app.clone(); let format = format.to_ascii_lowercase();
    tokio::task::spawn_blocking(move || export_results(&app_for_export, &format, &results)).await.map_err(|error| error.to_string())?
}
#[tauri::command]
pub fn network_monitor_open_exports(app: AppHandle) -> Result<(), String> {
    let directory = monitor_directory(&app)?.join("exports");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    app.opener().open_path(directory.to_string_lossy().to_string(), None::<&str>)
        .map_err(|error| format!("Не удалось открыть папку экспорта: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_private_and_loopback_targets() {
        assert!(!is_public_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("192.168.1.1".parse().unwrap()));
        assert!(!is_public_ip("10.0.0.1".parse().unwrap()));
        assert!(is_public_ip("1.1.1.1".parse().unwrap()));
    }
    #[test]
    fn default_targets_cover_required_groups() {
        let targets = default_targets();
        for group in ["Видео", "Общение", "Мессенджеры", "Контрольные"] {
            assert!(targets.iter().any(|target| target.group_name == group));
        }
    }
    #[test]
    fn target_parser_accepts_https_and_rejects_localhost() {
        let target = validate_target_input("Example", "https://example.com/").unwrap();
        assert_eq!(target.host, "example.com");
        assert!(validate_target_input("Local", "https://localhost").is_err());
    }
    #[test]
    fn csv_escaping_quotes_commas_and_newlines() {
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("a\"b"), "\"a\"\"b\"");
    }
}
