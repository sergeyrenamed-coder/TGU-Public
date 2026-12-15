use crate::tcp_observation::Observation;
use serde::Serialize;
use std::{collections::HashMap, sync::{Arc, Mutex}};
use std::{net::SocketAddr, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tauri::AppHandle;
use tokio::{net::TcpStream, time::timeout};

const TCP_TIMEOUT: Duration = Duration::from_millis(1500);
const DC_PARALLELISM: usize = 8;

// Registered for a single loopback connection before sending CONNECT.
// The key never leaves the process. A cancelled check drops its registration.
#[derive(Default)]
pub(crate) struct ProbeRegistry(Mutex<HashMap<SocketAddr, ProbeTrace>>);

struct Registration<'a>(&'a ProbeRegistry, SocketAddr);

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.0.take(self.1);
    }
}

impl ProbeRegistry {
    fn register(&self, address: SocketAddr, trace: &ProbeTrace) -> Registration<'_> {
        if let Ok(mut pending) = self.0.lock() {
            pending.insert(address, trace.clone());
        }
        Registration(self, address)
    }

    pub(crate) fn take(&self, address: SocketAddr) -> ProbeTrace {
        self.0.lock().ok().and_then(|mut pending| pending.remove(&address)).unwrap_or_default()
    }
}

#[derive(Default, Clone)]
pub(crate) struct ProbeTrace(Option<Arc<Mutex<ProxyDetails>>>);

impl ProbeTrace {
    pub(crate) fn new() -> Self {
        Self(Some(Arc::new(Mutex::new(ProxyDetails::default()))))
    }

    pub(crate) fn enabled(&self) -> bool { self.0.is_some() }

    pub(crate) fn update(&self, change: impl FnOnce(&mut ProxyDetails)) {
        if let Some(data) = &self.0 {
            if let Ok(mut details) = data.lock() {
                change(&mut details);
            }
        }
    }

    fn attach(&self, check: &mut NetworkCheck) {
        self.update(|details| {
            details.finish_tcp();
            check.tcp_info = details.tcp_info.clone();
            check.resolved_ips = details.resolved_ips.clone();
            check.dns_ms = details.dns_ms;
            check.tcp_ms = details.tcp_ms;
            check.remote_address = details.remote_address.clone();
            check.local_address = details.local_address.clone();
            if check.failed_stage.as_deref() == Some("connect") && matches!(details.stage, "dns" | "tcp") {
                check.failed_stage = Some(details.stage.into());
                if let Some(error) = &details.error {
                    check.detail = error.clone();
                }
            }
            if details.family_unavailable {
                check.failed_stage = Some("dns".into());
                check.outcome = "no_family_address".into();
                check.detail = "No addresses for requested IP family".into();
                check.io_error = None;
                check.os_error = None;
            }
            check.proxy = Some(details.clone());
        });
    }
}

#[derive(Copy, Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) enum Family { IPv4, IPv6 }

impl Family {
    pub fn matches(self, addr: &SocketAddr) -> bool {
        addr.is_ipv4() == (self == Self::IPv4)
    }
}

#[derive(Default, Debug, Clone, Serialize)]
pub(crate) struct ProxyDetails {
    #[serde(skip)]
    pub family: Option<Family>,
    #[serde(skip)]
    pub family_unavailable: bool,
    #[serde(skip)]
    pub tcp_info: Observation,
    #[serde(skip)]
    pub resolved_ips: Vec<String>,
    pub upstream_error: Option<&'static str>,
    pub upstream_os_error: Option<i32>,
    pub upstream_eof: bool,
    pub first_record_type: Option<&'static str>,
    pub stage: &'static str,
    pub attempts: Vec<String>,
    pub bytes_up: u64,
    pub bytes_down: u64,
    pub modified: bool,
    pub paced_writes: u64,
    pub applied_plan: Option<crate::rnmd_ai::Plan>,
    pub paced_ms: Option<u64>,
    pub first_reply_ms: Option<u64>,
    pub error: Option<String>,
    #[serde(skip)]
    pub connected_at: Option<Instant>,
    #[serde(skip)]
    pub tcp_start: Option<Instant>,
    #[serde(skip)]
    pub dns_ms: Option<u64>,
    #[serde(skip)]
    pub tcp_ms: Option<u64>,
    #[serde(skip)]
    pub remote_address: Option<String>,
    #[serde(skip)]
    pub local_address: Option<String>,
}

impl ProxyDetails {
    pub fn record_error(&mut self, error: &std::io::Error) {
        self.upstream_error = Some(classify_io(error));
        self.upstream_os_error = error.raw_os_error();
    }

    pub fn finish_tcp(&mut self) {
        if let Some(started) = self.tcp_start.take() {
            self.tcp_ms = Some(started.elapsed().as_millis() as u64);
        }
    }

    pub fn received(&mut self, n: usize) {
        if self.bytes_down == 0 {
            self.first_reply_ms = self.connected_at.map(|t| t.elapsed().as_millis() as u64);
        }
        self.bytes_down += n as u64;
    }
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct NetworkCheck {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) family: Option<Family>,
    pub media: bool,
    pub media_bytes: Option<u64>,
    pub classification: &'static str,
    pub(crate) tcp_info: Observation,
    pub io_error: Option<&'static str>,
    pub os_error: Option<i32>,
    pub websocket: bool,
    pub connect_ms: Option<u64>,
    pub tls_version: Option<String>,
    pub cipher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) proxy: Option<ProxyDetails>,
    pub host: String,
    pub dns_ms: Option<u64>,
    pub tcp_ms: Option<u64>,
    pub https_ms: Option<u64>,
    pub tls_ms: Option<u64>,
    pub http_ms: Option<u64>,
    pub adapter_name: Option<String>,
    pub resolved_ips: Vec<String>,
    pub remote_address: Option<String>,
    pub local_address: Option<String>,
    pub failed_stage: Option<String>,
    pub tcp_443: bool,
    pub tls_http: bool,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
    pub detail: String,
    pub outcome: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DcPortCheck {
    pub dc_label: String,
    pub address: String,
    pub address_family: String,
    pub source: String,
    pub port: u16,
    pub reachable: bool,
    pub elapsed_ms: u64,
    pub detail: String,
    pub outcome: String,
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct DiagnosticsSnapshot {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extended_checks: Vec<NetworkCheck>,
    pub extended_at_ms: Option<u64>,
    pub generated_at_ms: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gateway_checks: Vec<NetworkCheck>,
    pub gateway_checked_at_ms: Option<u64>,
    pub network_checks: Vec<NetworkCheck>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rnmd_checks: Vec<NetworkCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rnmd_session: Option<u64>,
    pub rnmd_mode: Option<&'static str>,
    pub dc_checks: Vec<DcPortCheck>,
    pub network_successes: usize,
    pub network_total: usize,
    pub dc_successes: usize,
    pub dc_total: usize,
}

#[derive(Clone, Copy)]
struct DcTarget {
    label: &'static str,
    address: &'static str,
    family: &'static str,
    source: &'static str,
}

const TARGETS: &[DcTarget] = &[
    DcTarget { label: "DC1", address: "149.154.175.53", family: "IPv4", source: "Pyrogram reference" },
    DcTarget { label: "DC1", address: "2001:b28:f23d:f001::a", family: "IPv6", source: "Pyrogram reference" },
    DcTarget { label: "DC2", address: "149.154.167.51", family: "IPv4", source: "Pyrogram / OONI reference" },
    DcTarget { label: "DC2", address: "2001:67c:4e8:f002::a", family: "IPv6", source: "Pyrogram reference" },
    DcTarget { label: "DC3", address: "149.154.175.100", family: "IPv4", source: "Pyrogram / OONI reference" },
    DcTarget { label: "DC3", address: "2001:b28:f23d:f003::a", family: "IPv6", source: "Pyrogram reference" },
    DcTarget { label: "DC4", address: "149.154.167.91", family: "IPv4", source: "Pyrogram / OONI reference" },
    DcTarget { label: "DC4", address: "2001:67c:4e8:f004::a", family: "IPv6", source: "Pyrogram reference" },
    DcTarget { label: "DC5", address: "91.108.56.130", family: "IPv4", source: "Pyrogram reference" },
    DcTarget { label: "DC5", address: "2001:b28:f23f:f005::a", family: "IPv6", source: "Pyrogram reference" },
    DcTarget { label: "Additional access point", address: "149.154.175.50", family: "IPv4", source: "OONI Telegram test reference" },
    DcTarget { label: "Additional access point", address: "149.154.171.5", family: "IPv4", source: "OONI Telegram test reference" },
    DcTarget { label: "Additional access point", address: "95.161.76.100", family: "IPv4", source: "OONI Telegram test reference" },
];

pub(crate) const NETWORK_HOSTS: &[&str] = &[
    "web.telegram.org",
    "api.telegram.org",
    "telegram.org",
    "t.me",
    "example.com",
    "www.cloudflare.com",
    "www.youtube.com",
    "youtu.be",
    "i.ytimg.com",
    "youtubei.googleapis.com",
    "redirector.googlevideo.com",
    "discord.com",
    "gateway.discord.gg",
    "cdn.discordapp.com",
    "media.discordapp.net",
];

fn classify_io(error: &std::io::Error) -> &'static str {
    match error.raw_os_error() {
        Some(10051 | 10065 | 101 | 113) => "no_route",
        Some(10060) => "timeout",
        _ => match error.kind() {
            std::io::ErrorKind::ConnectionRefused => "refused",
            std::io::ErrorKind::ConnectionReset => "reset",
            std::io::ErrorKind::ConnectionAborted => "aborted",
            std::io::ErrorKind::UnexpectedEof => "unexpected_eof",
            std::io::ErrorKind::BrokenPipe => "broken_pipe",
            std::io::ErrorKind::InvalidData => "invalid_data",
            std::io::ErrorKind::TimedOut => "timeout",
            _ => "network_error",
        }
    }
}

pub(crate) async fn connect_tunnel(
    host: &str, port: u16, registry: &ProbeRegistry, trace: &ProbeTrace,
) -> std::io::Result<TcpStream> {
    use tokio::io::AsyncWriteExt;
    if !crate::dpi_lab::allowed(host) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let _registration = registry.register(stream.local_addr()?, trace);
    let request = format!("CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let response = crate::dpi_lab::read_head(&mut stream).await?;
    if !response.starts_with("HTTP/1.1 200 ") {
        return Err(std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "RNMD CONNECT failed"));
    }
    Ok(stream)
}

async fn check_network_host(host: &'static str, probes: Option<&ProbeRegistry>, websocket: bool) -> NetworkCheck {
    probe(host, probes, if websocket { Test::Gateway } else { Test::Http }).await
}

#[derive(Copy, Clone)]
enum Test { Http, Gateway, Family(Family), Media }

async fn probe(host: &'static str, probes: Option<&ProbeRegistry>, test: Test) -> NetworkCheck {
    let trace = if probes.is_some() { ProbeTrace::new() } else { ProbeTrace::default() };
    let family = match test { Test::Family(f) => Some(f), _ => None };
    trace.update(|p| p.family = family);
    let mut check = NetworkCheck {
        host: host.into(), websocket: matches!(test, Test::Gateway), family,
        media: matches!(test, Test::Media), ..Default::default()
    };
    check = run_host_check(host, probes, &trace, check).await;
    trace.attach(&mut check);
    check.classification = crate::monitor_report::classify(&check);
    check
}

async fn run_host_check(host: &'static str, probes: Option<&ProbeRegistry>, trace: &ProbeTrace, mut check: NetworkCheck) -> NetworkCheck {
    let started = Instant::now();
    macro_rules! fail {
        ($stage:expr, $outcome:expr, $detail:expr) => {{
            check.failed_stage = Some($stage.into());
            check.outcome = $outcome.into();
            check.detail = $detail;
            check.elapsed_ms = started.elapsed().as_millis() as u64;
            return check;
        }};
    }
    macro_rules! io_fail {
        ($stage:expr, $outcome:expr, $err:ident) => {{
            check.io_error = Some(classify_io(&$err));
            check.os_error = $err.raw_os_error();
            fail!($stage, $outcome, $err.to_string())
        }};
    }
    let mut stream = if let Some(registry) = probes {
        let tunnel = timeout(Duration::from_secs(3), connect_tunnel(host, crate::dpi_lab::PORT, registry, trace)).await;
        check.connect_ms = Some(started.elapsed().as_millis() as u64);
        match tunnel {
            Ok(Ok(stream)) => {
                check.tcp_443 = true;
                stream
            }
            Ok(Err(e)) => io_fail!("connect", "proxy_error", e),
            Err(_) => fail!("connect", "timeout", "RNMD CONNECT timed out".into()),
        }
    } else {
        let dns = timeout(TCP_TIMEOUT, tokio::net::lookup_host((host, 443))).await;
        check.dns_ms = Some(started.elapsed().as_millis() as u64);
        let mut addresses: Vec<SocketAddr> = match dns {
            Ok(Ok(iter)) => iter.collect(),
            Ok(Err(e)) => io_fail!("dns", "dns_error", e),
            Err(_) => fail!("dns", "timeout", "DNS timed out".into()),
        };
        check.resolved_ips = addresses.iter().map(|a| a.ip().to_string()).collect();
        check.resolved_ips.sort();
        check.resolved_ips.dedup();
        if addresses.is_empty() { fail!("dns", "dns_empty", "No DNS addresses".into()); }
        if let Some(family) = check.family {
            addresses.retain(|a| family.matches(a));
            if addresses.is_empty() {
                fail!("dns", "no_family_address", "No addresses for requested IP family".into());
            }
        }
        let tcp_start = Instant::now();
        let tcp = timeout(TCP_TIMEOUT, TcpStream::connect(addresses.as_slice())).await;
        check.tcp_ms = Some(tcp_start.elapsed().as_millis() as u64);
        let stream = match tcp {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => io_fail!("tcp", classify_io(&e), e),
            Err(_) => fail!("tcp", "timeout", "TCP/443 timed out".into()),
        };
        check.tcp_443 = true;
        check.local_address = stream.local_addr().ok().map(|a| a.ip().to_string());
        let remote = match stream.peer_addr() {
            Ok(a) => a,
            Err(e) => fail!("tcp", "network_error", e.to_string()),
        };
        check.remote_address = Some(remote.ip().to_string());
        stream
    };
    // On the proxied route the actual upstream is sampled inside the relay.
    if probes.is_none() { check.tcp_info.start(&stream); }
    let mut completed = async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio_rustls::rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = match ClientConfig::builder_with_provider(std::sync::Arc::new(tokio_rustls::rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions() {
            Ok(builder) => builder.with_root_certificates(roots).with_no_client_auth(),
            Err(e) => fail!("tls", "client_error", e.to_string()),
        };
        let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config));
        let name = match ServerName::try_from(host.to_owned()) {
            Ok(name) => name,
            Err(e) => fail!("tls", "client_error", e.to_string()),
        };
        let tls_start = Instant::now();
        let result = timeout(Duration::from_secs(6), connector.connect(name, &mut stream)).await;
        check.tls_ms = Some(tls_start.elapsed().as_millis() as u64);
        let mut tls = match result {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => io_fail!("tls", "tls_error", e),
            Err(_) => fail!("tls", "timeout", "TLS handshake timed out".into()),
        };
        let connection = tls.get_ref().1;
        check.tls_version = connection.protocol_version().map(|version| format!("{version:?}"));
        check.cipher = connection.negotiated_cipher_suite().map(|suite| format!("{:?}", suite.suite()));
        let http_start = Instant::now();
        if check.media {
            let response = timeout(Duration::from_secs(4), crate::monitor_media::download(&mut tls, &mut check)).await;
            check.http_ms = Some(http_start.elapsed().as_millis() as u64);
            check.https_ms = Some(tls_start.elapsed().as_millis() as u64);
            match response {
                Ok(Ok(())) => {
                    check.outcome = "media_ok".into();
                    check.detail = format!("Image received, {} bytes", check.media_bytes.unwrap_or_default());
                }
                Ok(Err(reason)) => fail!("media", reason, reason.into()),
                Err(_) => fail!("media", "timeout", "Media download timed out".into()),
            }
            check.elapsed_ms = started.elapsed().as_millis() as u64;
            return check;
        }
        if check.websocket {
            let response = timeout(Duration::from_secs(3), gateway_hello(&mut tls, &mut check)).await;
            check.http_ms = Some(http_start.elapsed().as_millis() as u64);
            check.https_ms = Some(tls_start.elapsed().as_millis() as u64);
            match response {
                Ok(Ok(())) => {
                    check.outcome = "gateway_hello".into();
                    check.detail = "Discord Gateway Hello (op 10)".into();
                }
                Ok(Err(reason)) => fail!("websocket", reason, reason.into()),
                Err(_) => fail!("websocket", "timeout", "Gateway timed out".into()),
            }
            check.elapsed_ms = started.elapsed().as_millis() as u64;
            return check;
        }
        let result = timeout(Duration::from_secs(3), async {
            tls.write_all(format!("GET / HTTP/1.1\r\nHost: {host}\r\nUser-Agent: TGU-Desktop-Diagnostics/0.6\r\nConnection: close\r\n\r\n").as_bytes()).await?;
            let mut line = Vec::new();
            while line.len() < 4096 {
                let byte = tls.read_u8().await?;
                line.push(byte);
                if byte == b'\n' { break; }
            }
            let line = String::from_utf8_lossy(&line);
            let status = line.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).filter(|s| (100..=599).contains(s));
            if !line.starts_with("HTTP/") || status.is_none() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Invalid HTTP status line"));
            }
            Ok::<u16, std::io::Error>(status.unwrap())
        }).await;
        check.http_ms = Some(http_start.elapsed().as_millis() as u64);
        check.https_ms = Some(tls_start.elapsed().as_millis() as u64);
        match result {
            Ok(Ok(status)) => {
                check.tls_http = true;
                check.http_status = Some(status);
                check.outcome = "http_response".into();
                check.detail = format!("HTTP {status}");
            }
            Ok(Err(e)) => io_fail!("http", "http_error", e),
            Err(_) => fail!("http", "timeout", "HTTP response timed out".into()),
        }
        check.elapsed_ms = started.elapsed().as_millis() as u64;
        check
    }.await;
    if probes.is_none() { completed.tcp_info.sample(&stream); }
    completed
}

// A separate, infrequent probe. Never send Identify, tokens, or user messages.
async fn gateway_hello<S>(stream: S, check: &mut NetworkCheck) -> Result<(), &'static str>
where S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin {
    use futures_util::StreamExt;
    use tokio_tungstenite::{client_async_with_config, tungstenite::{Error, protocol::WebSocketConfig}};
    let config = WebSocketConfig::default().max_message_size(Some(16384)).max_frame_size(Some(16384));
    let (mut socket, response) = client_async_with_config(
        "wss://gateway.discord.gg/?v=10&encoding=json", stream, Some(config),
    ).await.map_err(|error| {
        if let Error::Http(response) = error {
            check.http_status = Some(response.status().as_u16());
        }
        "upgrade_failed"
    })?;
    check.http_status = Some(response.status().as_u16());
    check.tls_http = true;
    let message = socket.next().await.ok_or("closed")?.map_err(|_| "ws_read_error")?;
    let hello = message.is_text() && is_hello(&message.into_data());
    let _ = tokio::time::timeout(Duration::from_millis(100), socket.close(None)).await;
    if hello { Ok(()) } else { Err("unexpected_message") }
}

fn is_hello(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|value| {
        value["op"].as_u64() == Some(10)
            && value["d"]["heartbeat_interval"].as_u64().is_some_and(|n| n > 0)
    })
}

async fn check_dc_target(target: DcTarget, port: u16) -> DcPortCheck {
    let started = Instant::now();
    let result = timeout(TCP_TIMEOUT, TcpStream::connect((target.address, port))).await;
    let outcome = match &result { Err(_) => "timeout", Ok(Err(e)) => classify_io(e), _ => "ok" };
    let (reachable, detail) = match result {
        Ok(Ok(_)) => (true, "TCP connection established".to_string()),
        Err(_) => (false, "Connection timed out".to_string()),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::ConnectionRefused =>
            (false, "Connection refused".to_string()),
        Ok(Err(error)) => (false, format!("Network error: {error}")),
    };
    DcPortCheck {
        dc_label: target.label.into(),
        address: target.address.into(),
        address_family: target.family.into(),
        source: target.source.into(),
        port,
        reachable,
        elapsed_ms: started.elapsed().as_millis() as u64,
        detail,
        outcome: outcome.into(),
    }
}

fn adapter_addresses() -> std::collections::HashMap<String, String> {
    #[cfg(windows)]
    {
        if let Ok(interfaces) = if_addrs::get_if_addrs() {
            return interfaces.into_iter().map(|interface| {
                let ip = interface.ip().to_string();
                (ip, interface.name)
            }).collect();
        }
    }
    std::collections::HashMap::new()
}

#[tauri::command]
pub async fn diagnostics_run(_app: AppHandle) -> Result<DiagnosticsSnapshot, String> {
    run_checks(None).await
}

pub(crate) async fn run_checks(rnmd: Option<&crate::direct_obfuscation::Transport>) -> Result<DiagnosticsSnapshot, String> {
    run_cycle(rnmd, false).await
}

pub(crate) async fn run_cycle(rnmd: Option<&crate::direct_obfuscation::Transport>, extended: bool) -> Result<DiagnosticsSnapshot, String> {
    let adapters = tokio::task::spawn_blocking(adapter_addresses).await.unwrap_or_default();
    let network_future = async {
    let mut network_tasks = futures_util::stream::FuturesUnordered::new();
    for host in NETWORK_HOSTS {
        network_tasks.push(check_network_host(host, None, false));
    }
    let mut network_checks = Vec::new();
    while let Some(result) = futures_util::StreamExt::next(&mut network_tasks).await {
        network_checks.push(result);
    }
    network_checks.sort_by(|a, b| a.host.cmp(&b.host));

    network_checks
    };
    let rnmd_future = async {
        let Some(transport) = rnmd else { return Vec::new(); };
        let targets = NETWORK_HOSTS.iter().copied().filter(|h| crate::dpi_lab::allowed(h));
        futures_util::future::join_all(targets.map(|host| check_network_host(host, Some(transport.probes.as_ref()), false))).await
    };
    let dc_future = async {
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(DC_PARALLELISM));
    let mut dc_tasks = futures_util::stream::FuturesUnordered::new();
    for target in TARGETS.iter().copied() {
        for port in [80u16, 443u16] {
            let semaphore = semaphore.clone();
            dc_tasks.push(async move {
                let permit = semaphore.acquire_owned().await
                    .map_err(|e| format!("Diagnostics semaphore failed: {e}"))?;
                let result = check_dc_target(target, port).await;
                drop(permit);
                Ok::<_, String>(result)
            });
        }
    }

    let mut dc_checks = Vec::new();
    while let Some(result) = futures_util::StreamExt::next(&mut dc_tasks).await {
        dc_checks.push(result?);
    }
    dc_checks.sort_by(|a, b| {
        a.dc_label.cmp(&b.dc_label)
            .then_with(|| a.address_family.cmp(&b.address_family))
            .then_with(|| a.address.cmp(&b.address))
            .then_with(|| a.port.cmp(&b.port))
    });

    Ok::<_, String>(dc_checks)
    };
    let gateway_future = async {
        let Some(transport) = rnmd.filter(|_| extended) else { return Vec::new() };
        let host = "gateway.discord.gg";
        let (direct, proxy) = tokio::join!(
            check_network_host(host, None, true),
            check_network_host(host, Some(transport.probes.as_ref()), true)
        );
        vec![direct, proxy]
    };
    let extended_future = async {
        if !extended { return Vec::new(); }
        let mut tasks = Vec::new();
        // Keep family-specific and media tests separate from the nine regular pairs.
        for route in [None, rnmd.map(|t| t.probes.as_ref())].into_iter().take(if rnmd.is_some() { 2 } else { 1 }) {
            for host in NETWORK_HOSTS.iter().copied().filter(|h| crate::dpi_lab::allowed(h)) {
                for family in [Family::IPv4, Family::IPv6] {
                    tasks.push(probe(host, route, Test::Family(family)));
                }
            }
            for host in crate::monitor_media::HOSTS {
                tasks.push(probe(host, route, Test::Media));
            }
        }
        futures_util::future::join_all(tasks).await
    };
    let (mut network_checks, dc_checks, mut rnmd_checks, mut gateway_checks, mut extended_checks) =
        tokio::join!(network_future, dc_future, rnmd_future, gateway_future, extended_future);
    let dc_checks = dc_checks?;
    for check in network_checks.iter_mut().chain(rnmd_checks.iter_mut()).chain(gateway_checks.iter_mut()).chain(extended_checks.iter_mut()) {
        check.adapter_name = check.local_address.as_ref().and_then(|ip| adapters.get(ip)).cloned();
    }
    let network_successes = network_checks.iter().filter(|check| check.tls_http).count();
    let dc_successes = dc_checks.iter().filter(|check| check.reachable).count();
    let generated_at_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    Ok(DiagnosticsSnapshot {
        generated_at_ms,
        extended_at_ms: (!extended_checks.is_empty()).then_some(generated_at_ms),
        extended_checks,
        gateway_checked_at_ms: (!gateway_checks.is_empty()).then_some(generated_at_ms),
        gateway_checks,
        network_total: network_checks.len(),
        network_successes,
        dc_total: dc_checks.len(),
        dc_successes,
        network_checks,
        rnmd_checks,
        rnmd_session: rnmd.map(|t| t.session),
        rnmd_mode: rnmd.map(|t| t.mode()),
        dc_checks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn monitor_requires_a_successful_tunnel_and_rejects_other_hosts() {
        let targets = NETWORK_HOSTS.iter().filter(|host| crate::dpi_lab::allowed(host)).count();
        assert_eq!(targets, 9);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let registry = ProbeRegistry::default();
        let trace = ProbeTrace::new();
        assert!(connect_tunnel("example.com", port, &registry, &trace).await.is_err());
        for status in ["200 Connection Established", "502 Bad Gateway"] {
            let peer = async {
                use tokio::io::AsyncWriteExt;
                let (mut client, _) = listener.accept().await.unwrap();
                let request = crate::dpi_lab::read_head(&mut client).await.unwrap();
                assert!(request.starts_with("CONNECT discord.com:443 HTTP/1.1\r\n"));
                client.write_all(format!("HTTP/1.1 {status}\r\n\r\n").as_bytes()).await.unwrap();
            };
            let (result, _) = tokio::join!(connect_tunnel("discord.com", port, &registry, &trace), peer);
            assert!(registry.0.lock().unwrap().is_empty());
            assert_eq!(result.is_ok(), status.starts_with("200"));
        }
    }

    #[test]
    fn concurrent_probe_traces_are_isolated_and_cleaned_up() {
        let registry = ProbeRegistry::default();
        let first = ProbeTrace::new();
        let second = ProbeTrace::new();
        let a = "127.0.0.1:40001".parse().unwrap();
        let b = "127.0.0.1:40002".parse().unwrap();
        let registration = registry.register(a, &first);
        let cancelled = registry.register(b, &second);
        registry.take(a).update(|p| p.bytes_up = 20);
        drop(cancelled);
        drop(registration);
        assert!(registry.0.lock().unwrap().is_empty());
        first.update(|p| assert_eq!(p.bytes_up, 20));
        second.update(|p| assert_eq!(p.bytes_up, 0));
    }

    #[tokio::test]
    async fn gateway_requires_hello_after_upgrade() {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;
        for (frame, expected) in [(r#"{"op":10,"d":{"heartbeat_interval":45000}}"#, true), ("{}", false)] {
            let (client, server) = tokio::io::duplex(8192);
            let mut check = NetworkCheck::default();
            let peer = async {
                let mut ws = tokio_tungstenite::accept_async(server).await.unwrap();
                ws.send(Message::Text(frame.into())).await.unwrap();
            };
            let (result, _) = tokio::join!(gateway_hello(client, &mut check), peer);
            assert_eq!(check.http_status, Some(101));
            assert_eq!(result.is_ok(), expected);
        }
    }

    #[test]
    fn accepts_only_valid_gateway_hello() {
        assert!(is_hello(br#"{"op":10,"d":{"heartbeat_interval":41250}}"#));
        assert!(!is_hello(br#"{"op":10}"#));
        assert!(!is_hello(br#"{"op":0,"d":{"heartbeat_interval":10}}"#));
        assert!(!is_hello(b"bogus"));
    }

    #[test]
    fn address_families_do_not_fall_back() {
        let v4 = "192.0.2.1:443".parse().unwrap();
        let v6 = "[2001:db8::1]:443".parse().unwrap();
        assert!(Family::IPv4.matches(&v4) && !Family::IPv4.matches(&v6));
        assert!(Family::IPv6.matches(&v6) && !Family::IPv6.matches(&v4));
        let trace = ProbeTrace::new();
        trace.update(|p| p.family_unavailable = true);
        let mut check = NetworkCheck::default();
        trace.attach(&mut check);
        assert_eq!(check.outcome, "no_family_address");
    }

    #[test]
    fn distinguishes_reset_eof_and_timeout() {
        use std::io::ErrorKind::*;
        assert_eq!(classify_io(&ConnectionReset.into()), "reset");
        assert_eq!(classify_io(&UnexpectedEof.into()), "unexpected_eof");
        assert_eq!(classify_io(&TimedOut.into()), "timeout");
    }

    #[test]
    fn includes_reference_ports_for_all_five_telegram_data_centers() {
        let labels: std::collections::HashSet<_> = TARGETS.iter().map(|target| target.label).collect();
        for dc in ["DC1", "DC2", "DC3", "DC4", "DC5"] {
            assert!(labels.contains(dc));
        }
        assert!(TARGETS.iter().any(|target| target.family == "IPv6"));
        assert_eq!(NETWORK_HOSTS.len(), 15);
    }
}
