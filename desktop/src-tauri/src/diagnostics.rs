use serde::Serialize;
use std::{net::SocketAddr, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tauri::AppHandle;
use tokio::{net::TcpStream, time::timeout};

const TCP_TIMEOUT: Duration = Duration::from_millis(1500);
const DC_PARALLELISM: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct NetworkCheck {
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

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsSnapshot {
    pub generated_at_ms: u64,
    pub network_checks: Vec<NetworkCheck>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rnmd_checks: Vec<NetworkCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rnmd_session: Option<u64>,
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

const NETWORK_HOSTS: &[&str] = &[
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
            std::io::ErrorKind::TimedOut => "timeout",
            _ => "network_error",
        }
    }
}

async fn connect_tunnel(host: &str, port: u16) -> std::io::Result<TcpStream> {
    use tokio::io::AsyncWriteExt;
    if !crate::dpi_lab::allowed(host) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let request = format!("CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let response = crate::dpi_lab::read_head(&mut stream).await?;
    if !response.starts_with("HTTP/1.1 200 ") {
        return Err(std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "RNMD CONNECT failed"));
    }
    Ok(stream)
}

async fn check_network_host(host: &'static str, via_rnmd: bool) -> NetworkCheck {
    let started = Instant::now();
    let mut check = NetworkCheck {
        host: host.into(), dns_ms: None, tcp_ms: None, https_ms: None, tls_ms: None, http_ms: None, adapter_name: None,
        resolved_ips: vec![], remote_address: None, local_address: None,
        failed_stage: None, tcp_443: false, tls_http: false, http_status: None,
        elapsed_ms: 0, detail: String::new(), outcome: String::new(),
    };
    macro_rules! fail {
        ($stage:expr, $outcome:expr, $detail:expr) => {{
            check.failed_stage = Some($stage.into());
            check.outcome = $outcome.into();
            check.detail = $detail;
            check.elapsed_ms = started.elapsed().as_millis() as u64;
            return check;
        }};
    }
    let stream = if via_rnmd {
        let tunnel = timeout(Duration::from_secs(3), connect_tunnel(host, crate::dpi_lab::PORT)).await;
        check.tcp_ms = Some(started.elapsed().as_millis() as u64);
        match tunnel {
            Ok(Ok(stream)) => {
                check.tcp_443 = true;
                stream
            }
            Ok(Err(e)) => fail!("connect", "proxy_error", e.to_string()),
            Err(_) => fail!("connect", "timeout", "RNMD CONNECT timed out".into()),
        }
    } else {
        let dns = timeout(TCP_TIMEOUT, tokio::net::lookup_host((host, 443))).await;
        check.dns_ms = Some(started.elapsed().as_millis() as u64);
        let addresses: Vec<SocketAddr> = match dns {
            Ok(Ok(iter)) => iter.collect(),
            Ok(Err(e)) => fail!("dns", "dns_error", e.to_string()),
            Err(_) => fail!("dns", "timeout", "DNS timed out".into()),
        };
        check.resolved_ips = addresses.iter().map(|a| a.ip().to_string()).collect();
        check.resolved_ips.sort();
        check.resolved_ips.dedup();
        if addresses.is_empty() { fail!("dns", "dns_empty", "No DNS addresses".into()); }
        let tcp_start = Instant::now();
        let tcp = timeout(TCP_TIMEOUT, TcpStream::connect(addresses.as_slice())).await;
        check.tcp_ms = Some(tcp_start.elapsed().as_millis() as u64);
        let stream = match tcp {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => fail!("tcp", classify_io(&e), e.to_string()),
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
    let result = timeout(Duration::from_secs(3), connector.connect(name, stream)).await;
    check.tls_ms = Some(tls_start.elapsed().as_millis() as u64);
    let mut tls = match result {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => fail!("tls", "tls_error", e.to_string()),
        Err(_) => fail!("tls", "timeout", "TLS handshake timed out".into()),
    };
    let http_start = Instant::now();
    let result = timeout(Duration::from_secs(3), async {
        tls.write_all(format!("GET / HTTP/1.1\r\nHost: {host}\r\nUser-Agent: TGU-Desktop-Diagnostics/0.4\r\nConnection: close\r\n\r\n").as_bytes()).await?;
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
        Ok(Err(e)) => fail!("http", "http_error", e.to_string()),
        Err(_) => fail!("http", "timeout", "HTTP response timed out".into()),
    }
    check.elapsed_ms = started.elapsed().as_millis() as u64;
    check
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

pub(crate) async fn run_checks(rnmd_session: Option<u64>) -> Result<DiagnosticsSnapshot, String> {
    let adapters = tokio::task::spawn_blocking(adapter_addresses).await.unwrap_or_default();
    let network_future = async {
    let mut network_tasks = futures_util::stream::FuturesUnordered::new();
    for host in NETWORK_HOSTS {
        network_tasks.push(check_network_host(host, false));
    }
    let mut network_checks = Vec::new();
    while let Some(result) = futures_util::StreamExt::next(&mut network_tasks).await {
        network_checks.push(result);
    }
    network_checks.sort_by(|a, b| a.host.cmp(&b.host));

    network_checks
    };
    let rnmd_future = async {
        if rnmd_session.is_none() {
            return Vec::new();
        }
        let targets = NETWORK_HOSTS.iter().copied().filter(|h| crate::dpi_lab::allowed(h));
        futures_util::future::join_all(targets.map(|host| check_network_host(host, true))).await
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
    let (mut network_checks, dc_checks, rnmd_checks) = tokio::join!(network_future, dc_future, rnmd_future);
    let dc_checks = dc_checks?;
    for check in &mut network_checks {
        check.adapter_name = check.local_address.as_ref().and_then(|ip| adapters.get(ip)).cloned();
    }
    let network_successes = network_checks.iter().filter(|check| check.tls_http).count();
    let dc_successes = dc_checks.iter().filter(|check| check.reachable).count();
    Ok(DiagnosticsSnapshot {
        generated_at_ms: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64,
        network_total: network_checks.len(),
        network_successes,
        dc_total: dc_checks.len(),
        dc_successes,
        network_checks,
        rnmd_checks,
        rnmd_session,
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
        assert!(connect_tunnel("example.com", port).await.is_err());
        for status in ["200 Connection Established", "502 Bad Gateway"] {
            let peer = async {
                use tokio::io::AsyncWriteExt;
                let (mut client, _) = listener.accept().await.unwrap();
                let request = crate::dpi_lab::read_head(&mut client).await.unwrap();
                assert!(request.starts_with("CONNECT discord.com:443 HTTP/1.1\r\n"));
                client.write_all(format!("HTTP/1.1 {status}\r\n\r\n").as_bytes()).await.unwrap();
            };
            let (result, _) = tokio::join!(connect_tunnel("discord.com", port), peer);
            assert_eq!(result.is_ok(), status.starts_with("200"));
        }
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
