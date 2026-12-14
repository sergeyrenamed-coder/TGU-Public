//! Experimental bridge from TGU Desktop to the packaged RNMD Windows VPN provider.
//! The UDP receiver is a development-only loopback sink. It counts and drops test packets;
//! it is not a production VPN data plane and does not forward user traffic.
use serde::Serialize;
use std::{
    net::UdpSocket,
    process::Command,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::Duration,
};

const ENDPOINT: &str = "127.0.0.1:18440";
static SINK_RUNNING: AtomicBool = AtomicBool::new(false);
static PACKETS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
pub struct WindowsVpnStatus {
    sink_running: bool,
    packets: u64,
    bytes: u64,
    endpoint: &'static str,
}

fn ensure_loopback_sink() -> Result<(), String> {
    if SINK_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }

    let socket = match UdpSocket::bind(ENDPOINT) {
        Ok(socket) => socket,
        Err(error) => {
            SINK_RUNNING.store(false, Ordering::Release);
            return Err(format!("Не удалось открыть тестовый UDP-приёмник {ENDPOINT}: {error}"));
        }
    };
    if let Err(error) = socket.set_read_timeout(Some(Duration::from_millis(500))) {
        SINK_RUNNING.store(false, Ordering::Release);
        return Err(format!("Не удалось настроить UDP-приёмник: {error}"));
    }

    thread::Builder::new()
        .name("rnmd-vpn-test-sink".into())
        .spawn(move || {
            let mut buffer = vec![0u8; 65_535];
            loop {
                match socket.recv_from(&mut buffer) {
                    Ok((length, _peer)) => {
                        PACKETS.fetch_add(1, Ordering::Relaxed);
                        BYTES.fetch_add(length as u64, Ordering::Relaxed);
                    }
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            || error.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => break,
                }
            }
            SINK_RUNNING.store(false, Ordering::Release);
        })
        .map_err(|error| {
            SINK_RUNNING.store(false, Ordering::Release);
            format!("Не удалось запустить тестовый UDP-приёмник: {error}")
        })?;
    Ok(())
}

#[cfg(windows)]
fn activate_provider(action: &str) -> Result<(), String> {
    let uri = format!("rnmdvpn://{action}");
    Command::new("explorer.exe")
        .arg(uri)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Не удалось передать команду RNMD VPN Provider: {error}"))
}

#[tauri::command]
pub fn windows_vpn_connect() -> Result<WindowsVpnStatus, String> {
    #[cfg(windows)]
    {
        ensure_loopback_sink()?;
        activate_provider("connect")?;
        Ok(windows_vpn_status())
    }
    #[cfg(not(windows))]
    {
        Err("RNMD VPN Provider доступен только в Windows.".into())
    }
}

#[tauri::command]
pub fn windows_vpn_disconnect() -> Result<String, String> {
    #[cfg(windows)]
    {
        activate_provider("disconnect")?;
        Ok("Команда отключения передана RNMD VPN Provider.".into())
    }
    #[cfg(not(windows))]
    {
        Err("RNMD VPN Provider доступен только в Windows.".into())
    }
}

#[tauri::command]
pub fn windows_vpn_status() -> WindowsVpnStatus {
    WindowsVpnStatus {
        sink_running: SINK_RUNNING.load(Ordering::Acquire),
        packets: PACKETS.load(Ordering::Relaxed),
        bytes: BYTES.load(Ordering::Relaxed),
        endpoint: ENDPOINT,
    }
}
