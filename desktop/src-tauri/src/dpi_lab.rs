//! Explicit loopback CONNECT/PAC test transport. No transparent interception or MITM.
use serde::Serialize;
use crate::diagnostics::{ProbeRegistry, ProbeTrace};
use crate::direct_obfuscation::{paced_chunks, Profile, WRITE_GAP};
use std::time::Instant;
use crate::double_split::{self,PacketStats};
use std::{collections::VecDeque, io, sync::{Arc, Mutex as StdMutex, atomic::{AtomicU64, Ordering}}, time::Duration};
use tauri::{AppHandle, Manager};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, sync::Mutex, task::{JoinHandle, JoinSet}, time::{timeout, interval, MissedTickBehavior}};

const MAX_SESSIONS: usize = 96;
pub(crate) const PORT: u16 = 18439;
const CONTROL_HOST: &str = "example.com";
const HOSTS: &[&str] = &["youtube.com", "googlevideo.com", "ytimg.com", "youtu.be", "youtubei.googleapis.com", "youtube.googleapis.com", "discord.com", "discordapp.com", "discordapp.net", "discord.gg", "discord.media"];

fn domain(host: &str, suffix: &str) -> bool {
    host == suffix || host.strip_suffix(suffix).is_some_and(|p| p.ends_with('.'))
}
pub(crate) fn allowed(host: &str) -> bool { HOSTS.iter().any(|d| domain(host, d)) }
fn media(host: &str) -> bool { domain(host, "googlevideo.com") }
fn group(host: &str) -> &'static str {
    if host == CONTROL_HOST { "CONTROL" }
    else if media(host) { "GoogleVideo" }
    else if host.starts_with("discord") || ["discord.com","discordapp.com","discordapp.net","discord.gg","discord.media"].iter().any(|d|domain(host,d)) { "Discord" }
    else { "YouTube" }
}

fn be16(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(p..p+2)?.try_into().ok()?) as usize)
}

// Parse a complete initial ClientHello; malformed/partial records pass unchanged.
fn sni(b: &[u8]) -> Option<(usize, &str)> {
    if b.len() < 44 || b[0] != 22 || b[1] != 3 || b[5] != 1 || be16(b,3)? != b.len()-5 { return None; }
    let end = 9 + ((b[6] as usize)<<16) + ((b[7] as usize)<<8) + b[8] as usize;
    if end != b.len() { return None; }
    let mut p = 43;
    p += 1 + *b.get(p)? as usize;
    p += 2 + be16(b,p)?;
    p += 1 + *b.get(p)? as usize;
    let ext_end = p + 2 + be16(b,p)?;
    p += 2;
    if ext_end != end { return None; }
    while p+4 <= ext_end {
        let kind = be16(b,p)?;
        let next = p+4+be16(b,p+2)?;
        p += 4;
        if next > ext_end { return None; }
        if kind == 0 {
            let names_end = p+2+be16(b,p)?;
            p += 2;
            if names_end != next { return None; }
            while p+3 <= names_end {
                let t = b[p];
                let len = be16(b,p+1)?;
                p += 3;
                if p+len > names_end { return None; }
                if t == 0 && len > 1 {
                    return Some((p, std::str::from_utf8(b.get(p..p+len)?).ok()?));
                }
                p += len;
            }
            return None;
        }
        p = next;
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode { Paced, Rnmd, Direct, Micro(usize), Combined, DoubleSplit, PacketOnly, CombinedPacket, Hybrid }
fn mode(n: u16) -> Result<Mode,String> {
    match n { 0 => Ok(Mode::Direct), 2|4|8|16|32|64|128|256|512|1024 => Ok(Mode::Micro(n as usize)), 104 => Ok(Mode::Combined), 200 => Ok(Mode::DoubleSplit), 201 => Ok(Mode::PacketOnly), 202 => Ok(Mode::Hybrid), _ => Err("Неизвестный режим TLS.".into()) }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Scope { Legacy, Media, YouTube, Discord, All }
impl Scope {
    fn parse(s:&str)->Result<Self,String>{
        match s {"legacy"=>Ok(Self::Legacy),"media"=>Ok(Self::Media),"youtube"=>Ok(Self::YouTube),"discord"=>Ok(Self::Discord),"all"=>Ok(Self::All),_=>Err("Неизвестная область TLS.".into())}
    }
    fn id(self)->&'static str {
        match self {Self::Legacy=>"legacy",Self::Media=>"media",Self::YouTube=>"youtube",Self::Discord=>"discord",Self::All=>"all"}
    }
}
fn effective(host:&str, selected:Mode, scope:Scope)->Mode{
    if !allowed(host) {return Mode::Direct;}
    if !matches!(selected,Mode::Micro(_)|Mode::DoubleSplit|Mode::PacketOnly|Mode::Hybrid){return selected;}
    match scope {
        Scope::Legacy=>if media(host){selected}else{Mode::Combined},
        Scope::Media=>if media(host){selected}else{Mode::Direct},
        Scope::YouTube=>if matches!(group(host),"YouTube"|"GoogleVideo"){selected}else{Mode::Direct},
        Scope::Discord=>if group(host)=="Discord"{selected}else{Mode::Direct},
        Scope::All=>selected,
    }
}
fn mode_label(m:Mode)->String{
    match m {Mode::Paced=>"RNMD Paced".into(),Mode::Rnmd=>"RNMD Direct".into(),Mode::Direct=>"Direct".into(),Mode::Combined=>"Combined SNI".into(),Mode::Micro(n)=>format!("TLS Micro {n} B"),Mode::DoubleSplit=>"RNMD DoubleSplit".into(),Mode::PacketOnly=>"RNMD TCP Only".into(),Mode::CombinedPacket=>"Combined + TCP".into(),Mode::Hybrid=>"RNMD Hybrid".into()}
}
fn packet_mode(m:Mode)->bool{matches!(m,Mode::DoubleSplit|Mode::PacketOnly|Mode::CombinedPacket)}
const HYBRID_MODES:[Mode;4]=[Mode::PacketOnly,Mode::CombinedPacket,Mode::DoubleSplit,Mode::Direct];
#[derive(Default)]
struct TrialCounters{started:AtomicU64,handshake:AtomicU64,alert:AtomicU64,other:AtomicU64,empty:AtomicU64}
#[derive(Default)]
struct HybridGroup{next:AtomicU64,trials:[TrialCounters;4]}
#[derive(Serialize)]
struct TrialSnapshot{mode:String,started:u64,handshake:u64,alert:u64,other:u64,empty:u64}
#[derive(Serialize)]
struct HybridSnapshot{name:&'static str,trials:Vec<TrialSnapshot>}
impl HybridGroup{
    fn select(&self)->usize{
        let n=self.next.fetch_add(1,Ordering::Relaxed);
        // Initial balanced sample, then one exploration for every four trials.
        if n<12{return n as usize%4;}
        if n%4==0{return (n/4) as usize%4;}
        let load=|a:&AtomicU64|a.load(Ordering::Relaxed);
        (0..4).max_by_key(|&i|{
            let t=&self.trials[i];
            let h=load(&t.handshake);
            let resolved=h+load(&t.alert)+load(&t.other)+load(&t.empty);
            // Smoothed response score, not proof of usable HTTPS.
            ((h+1)*1000/(resolved+4),std::cmp::Reverse(load(&t.started)),std::cmp::Reverse(i))
        }).unwrap_or(0)
    }
    fn begin(&self,i:usize){self.trials[i].started.fetch_add(1,Ordering::Relaxed);}
    fn snapshot(&self,name:&'static str)->HybridSnapshot{
        let n=|a:&AtomicU64|a.load(Ordering::Relaxed);
        HybridSnapshot{name,trials:self.trials.iter().enumerate().map(|(i,t)|TrialSnapshot{mode:mode_label(HYBRID_MODES[i]),started:n(&t.started),handshake:n(&t.handshake),alert:n(&t.alert),other:n(&t.other),empty:n(&t.empty)}).collect()}
    }
}
const GROUP_NAMES:[&str;4]=["CONTROL","YouTube","GoogleVideo","Discord"];
fn group_index(host:&str)->usize{
    match group(host) {"CONTROL"=>0,"GoogleVideo"=>2,"Discord"=>3,_=>1}
}
fn record(header: &[u8], bytes: &[u8]) -> Vec<u8> {
    let len = (bytes.len() as u16).to_be_bytes();
    let mut out = vec![header[0],header[1],header[2],len[0],len[1]];
    out.extend_from_slice(bytes);
    out
}
fn plan(b: &[u8], host: &str, m: Mode) -> Vec<Vec<u8>> {
    let original = || vec![b.to_vec()];
    if matches!(m,Mode::Direct|Mode::Paced|Mode::PacketOnly|Mode::Hybrid) || b.len() > 16389 { return original(); }
    let Some((pos, name)) = sni(b) else { return original(); };
    if !name.eq_ignore_ascii_case(host) || !allowed(host) { return original(); }
    let payload = &b[5..];
    if m == Mode::Rnmd {
        return crate::direct_obfuscation::handshake_records(payload, pos - 5, name.len())
            .into_iter().map(|part| record(b, part)).collect();
    }
    if let Some(size) = match m {Mode::Micro(n)=>Some(n),Mode::DoubleSplit=>Some(double_split::TLS_CHUNK),_=>None} {
        if size == 0 || size >= payload.len() {return original();}
        return payload.chunks(size).map(|p| record(b,p)).collect();
    }
    // Same combined TLS record / first-byte write as Android for other target hosts.
    let cut = pos + 1 - 5;
    if cut == 0 || cut >= payload.len() { return original(); }
    let first = record(b,&payload[..cut]);
    vec![first[..1].to_vec(),first[1..].to_vec(),record(b,&payload[cut..])]
}

#[derive(Default)]
struct GroupCounters {
    app_bytes_down: AtomicU64,
    connected:AtomicU64, responses:AtomicU64, no_response:AtomicU64,
    rnmd: AtomicU64,
    direct:AtomicU64, micro:AtomicU64, combined:AtomicU64, double_split:AtomicU64, packet_only:AtomicU64, combined_packet:AtomicU64, unchanged:AtomicU64,
}
#[derive(Serialize)]
struct GroupSnapshot {
    name:&'static str, connected:u64, responses:u64, no_response:u64,
    rnmd: u64,
    direct:u64, micro:u64, combined:u64, double_split:u64, packet_only:u64, combined_packet:u64, unchanged:u64,
}
impl GroupCounters {
    fn applied(&self,m:Mode,modified:bool){
        let c=match (m,modified) {
            (Mode::Rnmd | Mode::Paced,true)=>&self.rnmd,
            (Mode::Direct,_)=>&self.direct,
            (Mode::Micro(_),true)=>&self.micro,
            (Mode::Combined,true)=>&self.combined,
            (Mode::DoubleSplit,true)=>&self.double_split,
            (Mode::PacketOnly,true)=>&self.packet_only,
            (Mode::CombinedPacket,true)=>&self.combined_packet,
            _=>&self.unchanged,
        };
        c.fetch_add(1,Ordering::Relaxed);
    }
    fn snapshot(&self,name:&'static str)->GroupSnapshot {
        let n=|x:&AtomicU64|x.load(Ordering::Relaxed);
        GroupSnapshot{name,rnmd:n(&self.rnmd),connected:n(&self.connected),responses:n(&self.responses),no_response:n(&self.no_response),direct:n(&self.direct),micro:n(&self.micro),combined:n(&self.combined),double_split:n(&self.double_split),packet_only:n(&self.packet_only),combined_packet:n(&self.combined_packet),unchanged:n(&self.unchanged)}
    }
}
#[derive(Default)]
struct Counters {
    ai: Option<Arc<crate::rnmd_ai::Controller>>,
    probes: Arc<ProbeRegistry>,
    groups:[GroupCounters;4],
    packet:Arc<PacketStats>,
    hybrid:[HybridGroup;4],
    accepted: AtomicU64, connected: AtomicU64, split: AtomicU64,
    writes: AtomicU64, errors: AtomicU64,
    paced: AtomicU64,
    pac_requests: AtomicU64, denied: AtomicU64,
    bytes_up: AtomicU64, bytes_down: AtomicU64,
    responses: AtomicU64, no_response: AtomicU64, clean_eof: AtomicU64,
    next_id: AtomicU64,
    recent: StdMutex<VecDeque<String>>,
    reason: StdMutex<String>,
}
impl Counters {
    fn reason(&self, s: &str) { if let Ok(mut r)=self.reason.lock() { *r=s.into(); } }
    fn event(&self, text: String) {
        if let Ok(mut list)=self.recent.lock() {
            if list.len() >= 40 { list.pop_front(); }
            list.push_back(text);
        }
    }
}
#[derive(Serialize)]
pub struct LabStatus {
    active: bool, mode: u16, pac_url: String, proxy_address: String,
    accepted: u64, connected: u64, split: u64, writes: u64, errors: u64, message: String,
    system_pac: bool, pac_message: String, scope: &'static str, groups: Vec<GroupSnapshot>, packet:double_split::PacketSnapshot, hybrid:Vec<HybridSnapshot>,
    pac_requests: u64, denied: u64, bytes_up: u64, bytes_down: u64,
    responses: u64, no_response: u64, clean_eof: u64, recent: Vec<String>,
}
const RNMD_MODE: u16 = 300;
const RNMD_CONTROL: u16 = 301;
const RNMD_PACED: u16 = 302;
const RNMD_NVIDIA: u16 = 303;

fn rnmd_profile(strategy: u16) -> Option<Profile> {
    match strategy {
        RNMD_MODE => Some(Profile::Rnmd),
        RNMD_CONTROL => Some(Profile::Control),
        RNMD_PACED => Some(Profile::Paced),
        RNMD_NVIDIA => Some(Profile::Nvidia),
        _ => None,
    }
}
struct Runtime { session: u64, job: JoinHandle<()>, stats: Arc<Counters>, mode: u16, scope: Scope, system_pac: bool, pac_note: crate::system_pac::Note }
#[derive(Default)]
pub struct LabState(Mutex<Option<Runtime>>);
impl LabState {
    pub(crate) async fn rnmd_status(&self) -> crate::direct_obfuscation::Transport {
        let state = self.0.lock().await;
        let Some(runtime) = state.as_ref() else { return Default::default(); };
        let Some(profile) = rnmd_profile(runtime.mode) else {
            return Default::default();
        };
        let status = snapshot(Some(runtime));
        crate::direct_obfuscation::Transport {
            session: runtime.session,
            controller: runtime.stats.ai.clone(),
            ai: runtime.stats.ai.as_ref().map(|controller| controller.view()),
            profile,
            control: profile == Profile::Control,
            googlevideo_app_bytes_down: runtime.stats.groups[2].app_bytes_down.load(Ordering::Relaxed),
            discord_app_bytes_down: runtime.stats.groups[3].app_bytes_down.load(Ordering::Relaxed),
            paced: runtime.stats.paced.load(Ordering::Relaxed),
            probes: runtime.stats.probes.clone(),
            active: status.active,
            system_pac: status.system_pac,
            connected: status.connected,
            modified: status.split,
            responses: status.responses,
            message: status.message,
            pac_message: status.pac_message,
        }
    }

    pub(crate) async fn active(&self)->bool { self.0.lock().await.as_ref().is_some_and(|r|!r.job.is_finished()) }
    pub async fn stop(&self) {
        let mut state = self.0.lock().await;
        if let Some(r) = state.as_mut() {
            if let Some(ai) = &r.stats.ai { ai.close(); }
            if !r.job.is_finished() {
                r.stats.reason("Остановлено.");
                r.job.abort();
                let _ = (&mut r.job).await;
            }
        }
    }
}
fn snapshot(r: Option<&Runtime>) -> LabStatus {
    let load = |c: &AtomicU64| c.load(Ordering::Relaxed);
    LabStatus {
        active: r.is_some_and(|r| !r.job.is_finished()),
        mode: r.map_or(4, |r|r.mode),
        scope: r.map_or(Scope::YouTube, |r|r.scope).id(),
        packet:r.map_or_else(||PacketStats::default().snapshot(),|r|r.stats.packet.snapshot()),
        hybrid:GROUP_NAMES.iter().enumerate().map(|(i,&name)|r.map_or_else(||HybridGroup::default().snapshot(name),|r|r.stats.hybrid[i].snapshot(name))).collect(),
        groups: GROUP_NAMES.iter().enumerate().map(|(i,&name)|r.map_or_else(||GroupCounters::default().snapshot(name),|r|r.stats.groups[i].snapshot(name))).collect(),
        pac_url: format!("http://127.0.0.1:{PORT}/proxy.pac"),
        proxy_address: format!("127.0.0.1:{PORT}"),
        accepted: r.map_or(0,|r|load(&r.stats.accepted)),
        connected: r.map_or(0,|r|load(&r.stats.connected)),
        split: r.map_or(0,|r|load(&r.stats.split)),
        writes: r.map_or(0,|r|load(&r.stats.writes)),
        errors: r.map_or(0,|r|load(&r.stats.errors)),
        system_pac: r.is_some_and(|r|r.system_pac && !r.job.is_finished()),
        pac_message: r.and_then(|r|r.pac_note.lock().ok().map(|s|s.clone())).unwrap_or_default(),
        pac_requests: r.map_or(0,|r|load(&r.stats.pac_requests)),
        denied: r.map_or(0,|r|load(&r.stats.denied)),
        bytes_up: r.map_or(0,|r|load(&r.stats.bytes_up)),
        bytes_down: r.map_or(0,|r|load(&r.stats.bytes_down)),
        responses: r.map_or(0,|r|load(&r.stats.responses)),
        no_response: r.map_or(0,|r|load(&r.stats.no_response)),
        clean_eof: r.map_or(0,|r|load(&r.stats.clean_eof)),
        recent: r.and_then(|r|r.stats.recent.lock().ok().map(|q|q.iter().rev().cloned().collect())).unwrap_or_default(),
        message: r.and_then(|r|r.stats.reason.lock().ok().map(|s|s.clone())).unwrap_or("Не запущено.".into()),
    }
}

fn pac() -> String {
    let tests = HOSTS.iter().map(|d| format!("host === \"{d}\" || dnsDomainIs(host, \".{d}\")")).collect::<Vec<_>>().join(" || ");
    format!("function FindProxyForURL(url, host) {{ host=host.toLowerCase(); if (host === \"{CONTROL_HOST}\" || {tests}) return \"PROXY 127.0.0.1:{PORT}\"; return \"DIRECT\"; }}")
}
fn system_pac() -> String {
    // Only HTTPS targets. Fail open to DIRECT if the local proxy is unavailable.
    pac().replace("if (host ===", "if (url.substring(0,6).toLowerCase() === \"https:\" && (host ===")
        .replace(") return \"PROXY", ")) return \"PROXY")
        .replace(&format!("127.0.0.1:{PORT}\""),&format!("127.0.0.1:{PORT}; DIRECT\""))
}
fn rnmd_pac() -> String {
    let domains = HOSTS.iter()
        .map(|host| format!("host === '{host}' || dnsDomainIs(host, '.{host}')"))
        .collect::<Vec<_>>().join(" || ");
    format!("function FindProxyForURL(url, host) {{
        host = host.toLowerCase();
        if (/^(https|wss):/i.test(url) && ({domains})) return 'PROXY 127.0.0.1:{PORT}; DIRECT';
        return 'DIRECT';
    }}")
}

fn authority(s: &str) -> Option<String> {
    let (host, port) = s.rsplit_once(':')?;
    let host = host.to_ascii_lowercase();
    if port != "443" || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') || (!allowed(&host) && host != CONTROL_HOST) { return None; }
    Some(host)
}
fn public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(a) => {
            let [x,y,_,_] = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_multicast() || a.is_unspecified() ||
                x == 0 || x >= 224 || (x == 100 && (64..=127).contains(&y)) || (x == 169 && y == 254))
        },
        std::net::IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() { return public_ip(v4.into()); }
            // Global unicast only. Do not connect to loopback/private/embedded LAN addresses.
            (a.segments()[0] & 0xe000) == 0x2000
        }
    }
}
pub(crate) async fn read_head(s: &mut TcpStream) -> std::io::Result<String> {
    let mut b = Vec::new();
    while b.len() < 8192 {
        b.push(s.read_u8().await?);
        if b.ends_with(b"\r\n\r\n") { return String::from_utf8(b).map_err(|_| std::io::ErrorKind::InvalidData.into()); }
    }
    Err(std::io::ErrorKind::InvalidData.into())
}
fn stage(label: &str, e: io::Error) -> io::Error {
    io::Error::new(e.kind(),format!("{label}: {e}; kind={:?}; win32={:?}",e.kind(),e.raw_os_error()))
}

async fn write_up(dst: &mut TcpStream, bytes: &[u8], stats: &Counters, trace: &ProbeTrace) -> io::Result<()> {
    dst.write_all(bytes).await.map_err(|e| {
        trace.update(|p| p.record_error(&e));
        stage("upstream write",e)
    })?;
    trace.update(|p| p.bytes_up += bytes.len() as u64);
    stats.bytes_up.fetch_add(bytes.len() as u64,Ordering::Relaxed);
    Ok(())
}

async fn first_record(src: &mut TcpStream, dst: &mut TcpStream, host: &str, m: Mode, stats: &Counters, label: &str, g:&GroupCounters, trace: &ProbeTrace) -> std::io::Result<Option<double_split::Guard>> {
    if m == Mode::Direct {
        g.applied(m,false);
        stats.event(format!("{label}: applied=Direct (unchanged stream)"));
        return Ok(None);
    }
    let first = src.read_u8().await.map_err(|e|stage("client first byte",e))?;
    if first != 22 { stats.event(format!("{label}: applied=unchanged (non-TLS first byte)")); write_up(dst,&[first],stats,trace).await?; g.applied(m,false); return Ok(None); }
    let mut header = [first,0,0,0,0];
    src.read_exact(&mut header[1..]).await.map_err(|e|stage("client TLS header",e))?;
    let len = u16::from_be_bytes([header[3],header[4]]) as usize;
    if header[1] != 3 || !(2..=16384).contains(&len) { stats.event(format!("{label}: applied=unchanged (unrecognized TLS header)")); write_up(dst,&header,stats,trace).await?; g.applied(m,false); return Ok(None); }
    let mut b = header.to_vec();
    b.resize(5+len,0);
    src.read_exact(&mut b[5..]).await.map_err(|e|stage("client TLS record",e))?;
    let valid = allowed(host) && sni(&b).is_some_and(|(_, name)| name.eq_ignore_ascii_case(host));
    if m == Mode::Paced && valid {
        let began = Instant::now();
        let applied = stats.ai.as_ref().map(|controller| controller.plan());
        let (chunks, gap) = if let Some(plan) = applied {
            (b.chunks(plan.chunk_size(b.len())), Duration::from_millis(plan.gap_ms.into()))
        } else {
            (paced_chunks(&b), WRITE_GAP)
        };
        let count = chunks.len();
        for (index, chunk) in chunks.enumerate() {
            if index > 0 && !gap.is_zero() {
                tokio::time::sleep(gap).await;
            }
            write_up(dst, chunk, stats, trace).await?;
            stats.writes.fetch_add(1, Ordering::Relaxed);
            trace.update(|p| p.paced_writes += 1);
        }
        let elapsed_ms = began.elapsed().as_millis() as u64;
        trace.update(|p| {
            p.paced_ms = Some(elapsed_ms);
            p.applied_plan = applied;
        });
        stats.paced.fetch_add(1, Ordering::Relaxed);
        g.applied(m, true);
        stats.event(format!("{label}: RNMD Paced, {count} writes, {elapsed_ms} ms"));
        return Ok(None);
    }
    let parts = plan(&b,host,m);
    let modified = parts.len()>1;
    // Packet-only keeps the TLS record byte-for-byte unchanged.
    let wants_packet=packet_mode(m) && valid;
    let guard=if wants_packet{
        let prefix:usize=parts.iter().map(Vec::len).sum();
        match double_split::Guard::start(dst.local_addr()?,dst.peer_addr()?,prefix,stats.packet.clone()){
            Ok(g)=>{stats.event(format!("{label}: WinDivert attached; initial stream {prefix} B"));Some(g)}
            Err(e)=>{stats.event(format!("{label}: packet setup failed: {e}"));return Err(io::Error::new(io::ErrorKind::Other,e));}
        }
    }else{
        if packet_mode(m){stats.packet.skipped();stats.event(format!("{label}: packet attach skipped (unrecognized or mismatched ClientHello)"));}
        None
    };
    let applied=if modified || guard.is_some() {mode_label(m)} else {"unchanged".into()};
    stats.event(format!("{label}: ClientHello {} B, SNI match={}, planned={}, writes={}",b.len(),sni(&b).is_some_and(|(_,name)|name.eq_ignore_ascii_case(host)),applied,parts.len()));
    if guard.is_some(){
        // Let the packet backend control TCP segmentation rather than depending on
        // small socket writes. Concatenation leaves the TLS record stream intact.
        let wire=parts.concat();
        write_up(dst,&wire,stats,trace).await?;
        if modified {stats.writes.fetch_add(1,Ordering::Relaxed);}
    }else{
        for (i,p) in parts.iter().enumerate() {
            if i>0 && m == Mode::Combined { tokio::time::sleep(Duration::from_millis(20)).await; }
            if i > 0 && m == Mode::Rnmd {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            write_up(dst,p,stats,trace).await?;
            if modified {stats.writes.fetch_add(1,Ordering::Relaxed);}
        }
    }
    trace.update(|p| p.modified = modified);
    if modified { stats.split.fetch_add(1,Ordering::Relaxed); }
    g.applied(m,modified||guard.is_some());
    stats.event(format!("{label}: applied={applied}; TLS parts={}; socket writes={}; packet attached={}",parts.len(),if guard.is_some(){1}else{parts.len()},guard.is_some()));
    Ok(guard)
}
// Count bytes as they actually flow; copy_bidirectional only reports totals on success.
async fn relay<R,W>(mut src:R,mut dst:W,down:bool,stats:&Counters,label:&str,seen:&std::sync::atomic::AtomicBool,g:&GroupCounters,mut guard:Option<double_split::Guard>,trial:Option<&TrialCounters>,trace:&ProbeTrace) -> io::Result<()>
where R:tokio::io::AsyncRead+Unpin+AsRef<TcpStream>,W:tokio::io::AsyncWrite+Unpin {
    let mut buf=[0u8;16384];
    loop {
        let n=if guard.is_some() || (down && trial.is_some() && !seen.load(Ordering::Relaxed)){
            timeout(Duration::from_secs(12),src.read(&mut buf)).await.map_err(|_|io::Error::new(io::ErrorKind::TimedOut,"Hybrid/packet first response timeout"))?
        } else if down && trace.enabled() {
            // read() is cancellation-safe. Only observe registered monitor sockets.
            let result = timeout(Duration::from_millis(250), src.read(&mut buf)).await;
            trace.update(|p| p.tcp_info.sample(src.as_ref()));
            match result {
                Err(_) => continue,
                Ok(result) => result,
            }
        } else { src.read(&mut buf).await }.map_err(|e| {
            if down { trace.update(|p| p.record_error(&e)); }
            stage(if down {"upstream read"} else {"client read"},e)
        })?;
        if n==0 {
            if down { trace.update(|p| p.upstream_eof = true); }
            dst.shutdown().await.map_err(|e|stage(if down {"client shutdown"} else {"upstream shutdown"},e))?;
            return Ok(());
        }
        if down {
            trace.update(|p| {
                if p.bytes_down == 0 { p.first_record_type = Some(match buf[0] {
                    21 => "alert", 22 => "handshake", 23 => "application_data", _ => "other",
                }); }
                p.received(n);
            });
        }
        if down && !seen.swap(true,Ordering::Relaxed) {
            drop(guard.take());
            stats.responses.fetch_add(1,Ordering::Relaxed);
            g.responses.fetch_add(1,Ordering::Relaxed);
            let kind=match buf[0] {22=>"TLS handshake",21=>"TLS alert",23=>"TLS appdata",_=>"other"};
            if let Some(t)=trial{
                let counter=match buf[0]{22=>&t.handshake,21=>&t.alert,_=>&t.other};
                counter.fetch_add(1,Ordering::Relaxed);
            }
            stats.event(format!("{label}: first server response {kind}, {n} B"));
        }
        dst.write_all(&buf[..n]).await.map_err(|e| {
            if !down { trace.update(|p| p.record_error(&e)); }
            stage(if down {"client write"} else {"upstream write"},e)
        })?;
        if down && !trace.enabled() {
            g.app_bytes_down.fetch_add(n as u64, Ordering::Relaxed);
        }
        if !down {
            trace.update(|p| p.bytes_up += n as u64);
        }
        (if down {&stats.bytes_down} else {&stats.bytes_up}).fetch_add(n as u64,Ordering::Relaxed);
    }
}

async fn handle(mut client: TcpStream, selected: Mode, scope:Scope, stats: Arc<Counters>, rnmd: bool) -> std::io::Result<()> {
    let head = timeout(Duration::from_secs(8),read_head(&mut client)).await.map_err(|_|io::Error::new(io::ErrorKind::TimedOut,"proxy header timeout"))?.map_err(|e|stage("proxy header",e))?;
    let mut fields = head.lines().next().unwrap_or("").split_whitespace();
    let method = fields.next().unwrap_or("");
    let target = fields.next().unwrap_or("");
    if method == "GET" && (target == "/proxy.pac" || target.starts_with("/proxy.pac?rnmd=")) {
        stats.pac_requests.fetch_add(1,Ordering::Relaxed);
        let body = if rnmd {
            rnmd_pac()
        } else if target == "/proxy.pac" { pac() } else { system_pac() };
        let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
        return client.write_all(reply.as_bytes()).await;
    }
    let Some(host) = (if method == "CONNECT" { authority(target).filter(|h| !rnmd || allowed(h)) } else { None }) else {
        stats.denied.fetch_add(1,Ordering::Relaxed);
        client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    };
    stats.accepted.fetch_add(1,Ordering::Relaxed);
    let id=stats.next_id.fetch_add(1,Ordering::Relaxed)+1;
    let label=format!("#{} {}",id,group(&host));
    let idx=group_index(&host);
    let g=&stats.groups[idx];
    let requested=effective(&host,selected,scope);
    let trial_idx=if requested==Mode::Hybrid{Some(stats.hybrid[idx].select())}else{None};
    let m=trial_idx.map_or(requested,|i|HYBRID_MODES[i]);
    let trial=trial_idx.map(|i|&stats.hybrid[idx].trials[i]);
    stats.event(format!("{label}: CONNECT selected={}, scope={}, planned={}",mode_label(selected),scope.id(),mode_label(m)));
    // Only the monitor registers a trace. Ordinary application sockets never do.
    let trace = stats.probes.take(client.peer_addr()?);
    if stats.ai.is_some() && !trace.enabled() {
        client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    }
    let started = Instant::now();
    trace.update(|p| p.stage = "dns");
    let upstream = timeout(Duration::from_secs(12), async {
        let addresses = tokio::net::lookup_host((host.as_str(),443)).await;
        trace.update(|p| p.dns_ms = Some(started.elapsed().as_millis() as u64));
        let mut addresses: Vec<_> = addresses?.collect();
        let mut unavailable = false;
        trace.update(|p| {
            p.resolved_ips = addresses.iter().map(|a| a.ip().to_string()).collect();
            p.resolved_ips.sort();
            p.resolved_ips.dedup();
            // The monitor can request a family only via its in-process registration.
            if let Some(family) = p.family {
                addresses.retain(|a| family.matches(a));
                unavailable = addresses.is_empty();
                p.family_unavailable = unavailable;
            }
        });
        if unavailable {
            return Err(io::Error::new(io::ErrorKind::AddrNotAvailable, "No address for this family"));
        }
        let tcp_start = Instant::now();
        trace.update(|p| {
            p.stage = "tcp";
            p.tcp_start = Some(tcp_start);
        });
        let mut last = std::io::Error::new(std::io::ErrorKind::NotConnected,"No public upstream");
        for addr in addresses.into_iter().filter(|a|public_ip(a.ip())).take(8) {
            trace.update(|p| p.attempts.push(addr.ip().to_string()));
            match timeout(Duration::from_secs(3),TcpStream::connect(addr)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(e)) => last=e,
                Err(_) => last=std::io::ErrorKind::TimedOut.into(),
            }
        }
        trace.update(|p| p.record_error(&last));
        Err(last)
    }).await;
    trace.update(|p| p.finish_tcp());
    let mut upstream = match upstream {
        Ok(Ok(s)) => s,
        result => {
            let error=match result {Ok(Err(e))=>stage("DNS/TCP connect",e),_=>io::Error::new(io::ErrorKind::TimedOut,"DNS/TCP connect timeout")};
            trace.update(|p| p.error = Some(error.to_string()));
            stats.event(format!("{label}: {error}"));
            client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            return Err(error);
        }
    };
    trace.update(|p| {
        p.tcp_info.start(&upstream);
        p.stage = "connected";
        p.remote_address = upstream.peer_addr().ok().map(|a| a.ip().to_string());
        p.local_address = upstream.local_addr().ok().map(|a| a.ip().to_string());
    });
    upstream.set_nodelay(true)?;
    client.set_nodelay(true)?;
    stats.connected.fetch_add(1,Ordering::Relaxed);
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
    g.connected.fetch_add(1,Ordering::Relaxed);
    let family=upstream.peer_addr().map(|a|if a.is_ipv4() {"IPv4"} else {"IPv6"}).unwrap_or("?");
    stats.event(format!("{label}: TCP connected ({family})"));
    let seen=std::sync::atomic::AtomicBool::new(false);
    trace.update(|p| p.connected_at = Some(Instant::now()));
    let mut trial_started=false;
    let result=async {
        let guard=timeout(Duration::from_secs(15),first_record(&mut client,&mut upstream,&host,m,&stats,&label,g,&trace)).await
            .map_err(|_|io::Error::new(io::ErrorKind::TimedOut,"initial TLS timeout"))??;
        if let Some(i)=trial_idx{
            // A packet profile is only eligible for learning when its handle
            // was attached, otherwise the trial would actually be Direct.
            if !packet_mode(m)||guard.is_some(){stats.hybrid[idx].begin(i);trial_started=true;}
        }
        let (cr,cw)=client.split();
        let (ur,uw)=upstream.split();
        tokio::try_join!(
            relay(cr,uw,false,&stats,&label,&seen,g,None,None,&trace),
            relay(ur,cw,true,&stats,&label,&seen,g,guard,if trial_started{trial}else{None},&trace)
        )?;
        Ok::<(),io::Error>(())
    }.await;
    if let Err(error) = &result {
        trace.update(|p| p.error = Some(error.to_string()));
    }
    if !seen.load(Ordering::Relaxed) {
        stats.no_response.fetch_add(1,Ordering::Relaxed);g.no_response.fetch_add(1,Ordering::Relaxed);
        if trial_started {if let Some(t)=trial{t.empty.fetch_add(1,Ordering::Relaxed);}}
    }
    match &result {
        Ok(()) => { stats.clean_eof.fetch_add(1,Ordering::Relaxed); stats.event(format!("{label}: EOF, server response={}",seen.load(Ordering::Relaxed))); }
        Err(e) => stats.event(format!("{label}: {e}")),
    }
    result
}

pub(crate) async fn authorized(app: &AppHandle, expected: Option<&str>) -> Result<String,String> {
    let account = crate::rnmd_id::rnmd_status(app.clone()).await?
        .filter(|a|a.has_tgu_plus).ok_or("Требуется активная лицензия TGU+.")?;
    if expected.is_some_and(|id| id != account.user_id.as_str()) { return Err("Аккаунт RNMD ID изменился.".into()); }
    Ok(account.user_id)
}
#[tauri::command]
pub async fn dpi_lab_status(app: AppHandle) -> LabStatus {
    let state = app.state::<LabState>();
    let r = state.0.lock().await;
    snapshot(r.as_ref())
}
#[tauri::command]
pub async fn dpi_lab_stop(app: AppHandle) -> LabStatus {
    app.state::<LabState>().stop().await;
    dpi_lab_status(app).await
}
#[tauri::command]
pub async fn dpi_lab_start(app: AppHandle, strategy: u16, system_pac: Option<bool>, scope:Option<String>) -> Result<LabStatus,String> {
    let _mode=crate::dpi_reference::MODE_LOCK.lock().await;
    if app.state::<crate::dpi_reference::ReferenceState>().active().await {return Err("Сначала останови эталонный движок.".into());}
    let m = mode(strategy)?;
    let scope=Scope::parse(scope.as_deref().unwrap_or("youtube"))?;
    start_transport(app, strategy, m, scope, system_pac.unwrap_or(false), None).await
}

// Both entry points hold MODE_LOCK so a start cannot race logout or another engine.
pub(crate) async fn start_rnmd(app: AppHandle, system_pac: bool, profile: Profile,
    ai: Option<Arc<crate::rnmd_ai::Controller>>) -> Result<(), String> {
    if profile == Profile::Nvidia && system_pac {
        return Err("Для экспериментов NVIDIA доступен только монитор.".into());
    }
    if (profile == Profile::Nvidia) != ai.is_some() {
        return Err("Проверь параметры режима NVIDIA.".into());
    }
    let (strategy, mode) = match profile {
        Profile::Control => (RNMD_CONTROL, Mode::Direct),
        Profile::Rnmd => (RNMD_MODE, Mode::Rnmd),
        Profile::Paced => (RNMD_PACED, Mode::Paced),
        Profile::Nvidia => (RNMD_NVIDIA, Mode::Paced),
    };
    start_transport(app, strategy, mode, Scope::All, system_pac, ai).await?;
    Ok(())
}

async fn start_transport(
    app: AppHandle, strategy: u16, m: Mode, scope: Scope, system_pac: bool,
    ai: Option<Arc<crate::rnmd_ai::Controller>>,
) -> Result<LabStatus, String> {
    let state = app.state::<LabState>();
    let mut r = state.0.lock().await;
    if r.as_ref().is_some_and(|r|!r.job.is_finished()) { return Err("Сначала выключи текущий режим.".into()); }
    let owner = authorized(&app,None).await?;
    if packet_mode(m)||m==Mode::Hybrid{
        let probe=tokio::task::spawn_blocking(crate::dpi::probe).await.map_err(|e|e.to_string())??;
        if !probe.driver_opened{return Err(probe.message);}
    }
    let listener = TcpListener::bind(("127.0.0.1",PORT)).await.map_err(|e|format!("Локальный порт {PORT}: {e}"))?;
    let pac_note=Arc::new(StdMutex::new(String::new()));
    let guard=if system_pac {
        Some(crate::system_pac::Guard::enable(&app,pac_note.clone())?)
    }else{None};
    let stats = Arc::new(Counters { ai, ..Default::default() });
    let rnmd = rnmd_profile(strategy).is_some();
    stats.reason(match strategy {
        RNMD_NVIDIA => "NVIDIA · тест параметров отправки. Консоль открыта в мониторе.",
        RNMD_PACED => "Первая запись TLS отправляется частями с паузами.",
        RNMD_CONTROL => "Контрольный прокси запущен. TLS передаётся без изменений.",
        RNMD_MODE => "RNMD Direct запущен.",
        _ => "Локальный тестовый прокси запущен.",
    });
    let task_stats=stats.clone();
    let task_app=app.clone();
    let job=tokio::spawn(async move {
        let guard=guard; // owned for full task lifetime, including abort
        let mut sessions=JoinSet::new();
        let mut ownership=interval(Duration::from_secs(5));
        ownership.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut check=interval(Duration::from_secs(60));
        check.set_missed_tick_behavior(MissedTickBehavior::Skip);
        check.tick().await;
        // A slow account check must not block accepting loopback probes. Keep the
        // refresh future owned by this task, with the original fail-closed deadline.
        let authorization_lost = async {
            loop {
                check.tick().await;
                if !matches!(timeout(Duration::from_secs(25), authorized(&task_app, Some(&owner))).await, Ok(Ok(_))) {
                    break;
                }
            }
        };
        tokio::pin!(authorization_lost);
        loop {
            tokio::select! {
                _ = ownership.tick(), if guard.is_some() => {
                    if !matches!(guard.as_ref().map(|g|g.still_owned()),Some(Ok(true))){
                        task_stats.reason("Остановлено: настройки системного PAC изменились или недоступны.");
                        break;
                    }
                }
                _ = &mut authorization_lost => {
                    task_stats.reason("Остановлено: не удалось подтвердить TGU+.");
                    break;
                }
                _ = sessions.join_next(), if !sessions.is_empty() => {}
                result = listener.accept() => match result {
                    Ok((socket,_)) => {
                        if sessions.len()>=MAX_SESSIONS { drop(socket); continue; }
                        let s=task_stats.clone();
                        sessions.spawn(async move {
                            if let Err(e)=handle(socket,m,scope,s.clone(),rnmd).await { s.errors.fetch_add(1,Ordering::Relaxed); s.event(format!("Connection error: {e}")); }
                        });
                    }
                    Err(_) => { task_stats.reason("Ошибка локального слушателя."); break; }
                }
            }
        }
        if let Some(ai) = &task_stats.ai { ai.close(); }
        sessions.shutdown().await;
        drop(guard);
    });
    *r=Some(Runtime{session:rand::random::<u32>() as u64 + 1,job,stats,mode:strategy,scope,system_pac,pac_note});
    Ok(snapshot(r.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hello(host: &str) -> Vec<u8> {
        let mut body=vec![3,3]; body.extend([0u8;32]);
        body.extend([0,0,2,0x13,1,1,0]);
        let mut ext=vec![0,0];
        let n=host.len();
        ext.extend(((n+5) as u16).to_be_bytes());
        ext.extend(((n+3) as u16).to_be_bytes());
        ext.push(0); ext.extend((n as u16).to_be_bytes()); ext.extend(host.as_bytes());
        body.extend((ext.len() as u16).to_be_bytes()); body.extend(ext);
        let mut hs=vec![1,0,((body.len()>>8)&255) as u8,(body.len()&255) as u8]; hs.extend(body);
        record(&[22,3,1],&hs)
    }
    #[test]
    fn rnmd_frames_preserve_the_handshake_and_limit_scope() {
        for host in ["www.youtube.com", "r1.googlevideo.com", "gateway.discord.gg", "discord.com"] {
            let input = hello(host);
            let parts = plan(&input, host, Mode::Rnmd);
            assert!(parts.len() >= 3);
            assert!(parts.iter().all(|p| p.len() > 5 && be16(p, 3) == Some(p.len() - 5)));
            let handshake: Vec<u8> = parts.iter().flat_map(|p| p[5..].iter().copied()).collect();
            assert_eq!(handshake, input[5..]);
            assert_eq!(plan(&input, "other.example", Mode::Rnmd), vec![input.clone()]);
            assert_eq!(plan(&input[..30], host, Mode::Rnmd), vec![input[..30].to_vec()]);
        }
        let pac = rnmd_pac();
        assert!(!pac.contains(CONTROL_HOST));
        assert!(pac.contains("wss"));
        assert!(!allowed("discord.com.evil.example"));
        assert!(!allowed("notyoutube.com"));
    }

    #[tokio::test]
    async fn rnmd_local_tls_round_trip() {
        local_tls_round_trip(Mode::Rnmd).await;
    }

    #[tokio::test]
    async fn paced_https_through_local_connect() {
        local_tls_round_trip(Mode::Paced).await;
    }

    #[tokio::test]
    async fn control_https_through_local_connect() {
        local_tls_round_trip(Mode::Direct).await;
    }

    async fn local_tls_round_trip(mode: Mode) {
        use tokio_rustls::{TlsAcceptor, TlsConnector, rustls::{
            ClientConfig, RootCertStore, ServerConfig, crypto::ring,
            pki_types::{PrivatePkcs8KeyDer, ServerName},
        }};
        let provider = Arc::new(ring::default_provider());
        for host in ["www.youtube.com", "discord.com"] {
            let identity = rcgen::generate_simple_self_signed(vec![host.to_string()]).unwrap();
            let cert = identity.cert.der().clone();
            let key = PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der());
            let mut roots = RootCertStore::empty();
            roots.add(cert.clone()).unwrap();
            let server = ServerConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions().unwrap().with_no_client_auth()
                .with_single_cert(vec![cert], key.into()).unwrap();
            let client = ClientConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions().unwrap()
                .with_root_certificates(roots).with_no_client_auth();

            let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let stats = Counters::default();
            let probe = ProbeTrace::new();
            let test = async {
                let serve = async {
                    let (socket, _) = origin.accept().await.unwrap();
                    let mut tls = TlsAcceptor::from(Arc::new(server)).accept(socket).await.unwrap();
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        request.push(tls.read_u8().await.unwrap());
                    }
                    tls.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").await.unwrap();
                    tls.flush().await.unwrap();
                    tls.shutdown().await.unwrap();
                };
                let forward = async {
                    let (mut incoming, address) = proxy.accept().await.unwrap();
                    let head = read_head(&mut incoming).await.unwrap();
                    assert!(head.starts_with(&format!("CONNECT {host}:443 ")));
                    let trace = stats.probes.take(address);
                    let mut outgoing = TcpStream::connect(origin.local_addr().unwrap()).await.unwrap();
                    outgoing.set_nodelay(true).unwrap();
                    incoming.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.unwrap();
                    let group = &stats.groups[group_index(host)];
                    trace.update(|p| p.connected_at = Some(Instant::now()));
                    first_record(&mut incoming, &mut outgoing, host, mode,
                        &stats, "test", group, &trace).await.unwrap();
                    let (cr, cw) = incoming.split();
                    let (ur, uw) = outgoing.split();
                    let seen = std::sync::atomic::AtomicBool::new(false);
                    let _ = tokio::try_join!(
                        relay(cr, uw, false, &stats, "test", &seen, group, None, None, &trace),
                        relay(ur, cw, true, &stats, "test", &seen, group, None, None, &trace)
                    );
                };
                let request = async {
                    let socket = crate::diagnostics::connect_tunnel(
                        host, proxy.local_addr().unwrap().port(), &stats.probes, &probe,
                    ).await.unwrap();
                    let name = ServerName::try_from(host).unwrap();
                    let mut tls = TlsConnector::from(Arc::new(client)).connect(name, socket).await.unwrap();
                    tls.write_all(format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes()).await.unwrap();
                    tls.flush().await.unwrap();
                    let mut status = [0; 12];
                    tls.read_exact(&mut status).await.unwrap();
                    assert_eq!(&status, b"HTTP/1.1 204");
                };
                tokio::join!(serve, forward, request);
            };
            timeout(Duration::from_secs(5), test).await.unwrap();
            assert_eq!(stats.split.load(Ordering::Relaxed), u64::from(mode == Mode::Rnmd));
            probe.update(|p| {
                assert_eq!(p.modified, mode == Mode::Rnmd);
                if mode == Mode::Paced {
                    assert!((2..=16).contains(&p.paced_writes));
                    assert!(p.paced_ms.unwrap() >= (p.paced_writes - 1) * 10);
                } else {
                    assert_eq!(p.paced_writes, 0);
                    assert!(p.paced_ms.is_none());
                }
                assert!(p.first_reply_ms.is_some());
                assert!(p.bytes_up > 0 && p.bytes_down > 0);
            });
        }
    }

    #[tokio::test]
    async fn control_forwards_client_hello_byte_for_byte() {
        verify_stream(Mode::Direct, "discord.com", false).await;
    }

    #[tokio::test]
    async fn paced_preserves_bytes_and_leaves_following_data_alone() {
        verify_stream(Mode::Paced, "discord.com", true).await;
        verify_stream(Mode::Paced, "www.youtube.com", false).await;
    }

    #[test]
    fn large_hello_has_bounded_write_count() {
        for size in [75, 300, 512, 513, 2048, 16389] {
            let input = vec![1u8; size];
            let chunks = paced_chunks(&input);
            assert!((2..=16).contains(&chunks.len()));
            assert_eq!(chunks.flatten().copied().collect::<Vec<_>>(), input);
        }
    }

    #[tokio::test]
    async fn nvidia_plan_changes_write_count_and_preserves_bytes() {
        verify_plan(Mode::Paced, "discord.com", true, true).await;
    }

    async fn verify_stream(mode: Mode, host: &str, paced: bool) {
        verify_plan(mode, host, paced, false).await;
    }

    async fn verify_plan(mode: Mode, host: &str, paced: bool, nvidia: bool) {
        let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(proxy.local_addr().unwrap()).await.unwrap();
        let (mut incoming, _) = proxy.accept().await.unwrap();
        let mut outgoing = TcpStream::connect(origin.local_addr().unwrap()).await.unwrap();
        let (mut server, _) = origin.accept().await.unwrap();
        let stats = Counters {
            ai: nvidia.then(|| Arc::new(crate::rnmd_ai::Controller::fixture())),
            ..Default::default()
        };
        let group = &stats.groups[group_index("discord.com")];
        let trace = ProbeTrace::new();
        let mut input = hello("discord.com");
        let chunks = if nvidia { 3 } else { paced_chunks(&input).len() };
        input.extend_from_slice(b"following bytes");
        client.write_all(&input).await.unwrap();
        client.shutdown().await.unwrap();
        let seen = std::sync::atomic::AtomicBool::new(false);
        first_record(&mut incoming, &mut outgoing, host, mode,
            &stats, "control", group, &trace).await.unwrap();
        let (reader, _writer) = incoming.split();
        relay(reader, outgoing, false, &stats, "control", &seen, group, None, None, &trace).await.unwrap();
        let mut received = Vec::new();
        server.read_to_end(&mut received).await.unwrap();
        assert_eq!(input, received);
        assert_eq!(stats.split.load(Ordering::Relaxed), 0);
        assert_eq!(stats.paced.load(Ordering::Relaxed), u64::from(paced));
        trace.update(|p| {
            assert_eq!(p.bytes_up, input.len() as u64);
            assert_eq!(p.paced_writes, if paced { chunks as u64 } else { 0 });
            assert_eq!(p.applied_plan, stats.ai.as_ref().map(|controller| controller.plan()));
            assert!(!p.modified);
        });
    }

    #[test] fn micro_preserves_handshake() {
        // Add an ordinary padding extension to model a large desktop ClientHello.
        for host in ["r1.googlevideo.com","www.youtube.com","discord.com"] {
            let mut h=hello(host);
            let ext_pos=50;
            let old_ext=be16(&h,ext_pos).unwrap();
            let padding=2100usize;
            h.extend([0,21]); h.extend((padding as u16).to_be_bytes()); h.resize(h.len()+padding,0);
            let ext=((old_ext+padding+4) as u16).to_be_bytes();
            h[ext_pos..ext_pos+2].copy_from_slice(&ext);
            let hs=h.len()-9; h[6]=(hs>>16) as u8; h[7]=(hs>>8) as u8; h[8]=hs as u8;
            let record_len=((h.len()-5) as u16).to_be_bytes(); h[3..5].copy_from_slice(&record_len);
            assert_eq!(sni(&h).map(|(_,s)|s),Some(host));
            assert_eq!(plan(&h,host,Mode::DoubleSplit),plan(&h,host,Mode::Micro(double_split::TLS_CHUNK)));
            for size in [2,4,8,16,32,64,128,256,512,1024] {
                assert_eq!(mode(size as u16).unwrap(),Mode::Micro(size));
                let p=plan(&h,host,Mode::Micro(size));
                assert!(p.len()>1);
                assert!(p.iter().all(|r|r.len()-5<=size && be16(r,3)==Some(r.len()-5)));
                assert_eq!(p.iter().flat_map(|r|r[5..].iter().copied()).collect::<Vec<_>>(),h[5..]);
            }
        }
        let h=hello("www.youtube.com");
        assert_eq!(plan(&h,"www.youtube.com",Mode::Micro(1024)),vec![h]);
    }
    #[test] fn scope_is_explicit() {
        let m=Mode::Micro(256);
        assert_eq!(effective("www.youtube.com",m,Scope::YouTube),m);
        assert_eq!(effective("r1.googlevideo.com",m,Scope::YouTube),m);
        assert_eq!(effective("discord.com",m,Scope::YouTube),Mode::Direct);
        assert_eq!(effective("www.youtube.com",m,Scope::Legacy),Mode::Combined);
        assert_eq!(effective("www.youtube.com",m,Scope::Media),Mode::Direct);
        assert_eq!(effective("discord.com",m,Scope::Discord),m);
        assert_eq!(effective("discord.com",m,Scope::All),m);
        assert_eq!(effective(CONTROL_HOST,m,Scope::All),Mode::Direct);
        assert_eq!(effective("unrelated.example",m,Scope::All),Mode::Direct);
        assert!(mode(2048).is_err());
        assert_eq!(effective("www.youtube.com",Mode::Hybrid,Scope::YouTube),Mode::Hybrid);
        assert_eq!(effective(CONTROL_HOST,Mode::Hybrid,Scope::All),Mode::Direct);
        let h=hello("www.youtube.com");
        assert_eq!(plan(&h,"www.youtube.com",Mode::PacketOnly),vec![h]);
        assert_eq!(effective("www.youtube.com",Mode::DoubleSplit,Scope::YouTube),Mode::DoubleSplit);
        assert_eq!(effective(CONTROL_HOST,Mode::DoubleSplit,Scope::All),Mode::Direct);
    }
    #[test] fn hybrid_explores_and_uses_signal(){
        let g=HybridGroup::default();
        for n in 0..12{assert_eq!(g.select(),n%4);}
        g.trials[1].handshake.store(6,Ordering::Relaxed);
        assert_eq!(g.select(),3); // scheduled exploration
        assert_eq!(g.select(),1);
    }
    #[test] fn combined_preserves_handshake() {
        let h=hello("discord.com"); let p=plan(&h,"discord.com",Mode::Combined);
        assert_eq!(p.len(),3);
        let first=[p[0].as_slice(),p[1].as_slice()].concat();
        assert_eq!([&first[5..],&p[2][5..]].concat(),h[5..]);
    }
    #[test] fn reject_wrong_hosts_and_malformed() {
        let h=hello("r1.googlevideo.com");
        assert_eq!(plan(&h,"discord.com",Mode::Micro(4)),vec![h.clone()]);
        for i in 0..h.len() { assert_eq!(plan(&h[..i],"r1.googlevideo.com",Mode::Micro(4)),vec![h[..i].to_vec()]); }
        assert!(authority("googlevideo.com.evil.example:443").is_none());
        assert!(authority("127.0.0.1:443").is_none());
        assert!(authority("discord.com:80").is_none());
        assert!(authority("DISCORD.COM:443").is_some());
        assert_eq!(authority("example.com:443").as_deref(),Some(CONTROL_HOST));
        assert!(authority("other.example.com:443").is_none());
        assert!(pac().contains("example.com"));
        assert!(system_pac().contains("https:"));
        assert!(system_pac().contains("PROXY 127.0.0.1:18439; DIRECT"));
        assert!(!allowed(CONTROL_HOST));
        assert!(!public_ip("192.168.1.1".parse().unwrap()));
        assert!(!public_ip("::1".parse().unwrap()));
    }
}
