//! Windows counters for a single diagnostic connection. No raw packets or payloads.
use serde::Serialize;
use tokio::net::TcpStream;

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct Observation {
    pub connected: Option<Sample>,
    pub latest: Option<Sample>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Sample {
    state: i32,
    age_ms: u64,
    mss: u32,
    timestamps: bool,
    pub rtt_us: u32,
    min_rtt_us: u32,
    pub in_flight: u32,
    cwnd: u32,
    snd_wnd: u32,
    rcv_wnd: u32,
    pub bytes_out: u64,
    pub bytes_in: u64,
    pub retrans_bytes: u32,
    reordered_bytes: u32,
    fast_retrans: u32,
    dup_acks: u32,
    pub timeout_episodes: u32,
    syn_retrans: u8,
}

impl Observation {
    pub fn start(&mut self, stream: &TcpStream) {
        self.sample(stream);
        self.connected = self.latest.clone();
    }

    pub fn sample(&mut self, stream: &TcpStream) {
        match read_sample(stream) {
            Ok(sample) => {
                self.latest = Some(sample);
                self.error = None;
            }
            // A closed socket can stop answering queries. Keep the last good sample.
            Err(error) => self.error = Some(error),
        }
    }
}

#[cfg(windows)]
fn read_sample(stream: &TcpStream) -> Result<Sample, String> {
    use std::{mem::size_of, os::windows::io::AsRawSocket, ptr};
    use windows_sys::Win32::Networking::WinSock::{
        WSAGetLastError, WSAIoctl, SIO_TCP_INFO, TCP_INFO_v0,
    };
    let version = 0u32;
    let size = size_of::<TCP_INFO_v0>() as u32;
    let mut returned = 0;
    // SAFETY: v0 contains integer fields only. Both buffers are live throughout
    // this synchronous ioctl and the stream owns the borrowed socket.
    let mut info: TCP_INFO_v0 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        WSAIoctl(
            stream.as_raw_socket() as usize, SIO_TCP_INFO,
            ptr::addr_of!(version).cast(), size_of::<u32>() as u32,
            ptr::addr_of_mut!(info).cast(), size,
            &mut returned, ptr::null_mut(), None,
        )
    };
    if result != 0 {
        return Err(format!("WSA {}", unsafe { WSAGetLastError() }));
    }
    if returned < size {
        return Err(format!("short TCP_INFO ({returned}/{size})"));
    }
    Ok(Sample {
        state: info.State as i32, age_ms: info.ConnectionTimeMs, mss: info.Mss,
        timestamps: info.TimestampsEnabled != 0, rtt_us: info.RttUs, min_rtt_us: info.MinRttUs,
        in_flight: info.BytesInFlight, cwnd: info.Cwnd, snd_wnd: info.SndWnd,
        rcv_wnd: info.RcvWnd, bytes_out: info.BytesOut, bytes_in: info.BytesIn,
        retrans_bytes: info.BytesRetrans, reordered_bytes: info.BytesReordered,
        fast_retrans: info.FastRetrans, dup_acks: info.DupAcksIn,
        timeout_episodes: info.TimeoutEpisodes, syn_retrans: info.SynRetrans,
    })
}

#[cfg(not(windows))]
fn read_sample(_: &TcpStream) -> Result<Sample, String> {
    Err("SIO_TCP_INFO requires Windows".into())
}

#[cfg(all(test, windows))]
#[tokio::test]
async fn reads_real_windows_socket_counters() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
    let (mut peer, _) = listener.accept().await.unwrap();
    let mut obs = Observation::default();
    obs.start(&client);
    assert!(obs.connected.is_some(), "{:?}", obs.error);
    peer.write_all(b"test").await.unwrap();
    let mut data = [0; 4];
    client.read_exact(&mut data).await.unwrap();
    obs.sample(&client);
    assert!(obs.error.is_none(), "{:?}", obs.error);
    assert!(obs.latest.unwrap().age_ms >= obs.connected.unwrap().age_ms);
}
