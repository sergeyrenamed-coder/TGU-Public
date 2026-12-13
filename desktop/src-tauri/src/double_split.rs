//! RNMD DoubleSplit: scoped packet segmentation of the proxy's own initial TLS stream.
//! No global port interception, forged payload, sequence overlap, or TLS interception.
use std::sync::atomic::{AtomicU64,Ordering};
use std::sync::Arc;
use std::net::SocketAddr;
use serde::Serialize;

pub const TLS_CHUNK:usize=128;
pub const TCP_CHUNK:usize=64;
#[derive(Default)]
pub struct PacketStats {
    attempts:AtomicU64, skipped:AtomicU64, setup_errors:AtomicU64, max_payload:AtomicU64,
    flows:AtomicU64, captured:AtomicU64, split:AtomicU64, segments:AtomicU64,
    passed:AtomicU64, unsupported:AtomicU64, errors:AtomicU64,
}
#[derive(Serialize)]
pub struct PacketSnapshot {
    attempts:u64,skipped:u64,setup_errors:u64,max_payload:u64,
    flows:u64,captured:u64,split:u64,segments:u64,passed:u64,unsupported:u64,errors:u64,
}
impl PacketStats {
    pub fn skipped(&self){self.skipped.fetch_add(1,Ordering::Relaxed);}
    pub fn snapshot(&self)->PacketSnapshot{
        let n=|v:&AtomicU64|v.load(Ordering::Relaxed);
        PacketSnapshot{attempts:n(&self.attempts),skipped:n(&self.skipped),setup_errors:n(&self.setup_errors),max_payload:n(&self.max_payload),flows:n(&self.flows),captured:n(&self.captured),split:n(&self.split),segments:n(&self.segments),passed:n(&self.passed),unsupported:n(&self.unsupported),errors:n(&self.errors)}
    }
}

#[derive(Clone,Copy,Debug)]
struct Layout { v6:bool,tcp:usize,data:usize,seq:u32 }
fn layout(p:&[u8])->Option<Layout>{
    let version=*p.first()?>>4;
    let (v6,tcp)=match version{
        4 if p.len()>=40 && p[0]&15==5 && p[9]==6 &&
            u16::from_be_bytes([p[2],p[3]]) as usize==p.len() &&
            u16::from_be_bytes([p[6],p[7]])==0x4000 => (false,20),
        6 if p.len()>=60 && p[6]==6 &&
            u16::from_be_bytes([p[4],p[5]]) as usize+40==p.len() => (true,40),
        _=>return None,
    };
    let data=tcp+((p[tcp+12]>>4) as usize)*4;
    if data<tcp+20 || data>=p.len() || p[tcp+13]&0x27!=0 {return None;}
    // Do not touch authenticated TCP options or unknown extensions.
    let mut i=tcp+20;
    while i<data{
        match p[i]{
            0=>break,
            1=>i+=1,
            kind=>{
                let len=*p.get(i+1)? as usize;
                if len<2 || i+len>data || !matches!(kind,5|8){return None;}
                if kind==8 && len!=10{return None;}
                if kind==5 && (len<10 || (len-2)%8!=0){return None;}
                i+=len;
            }
        }
    }
    Some(Layout{v6,tcp,data,seq:u32::from_be_bytes(p[tcp+4..tcp+8].try_into().ok()?)})
}
fn split_packet(p:&[u8],l:Layout,base:u32,prefix:usize)->Vec<Vec<u8>>{
    let off=l.seq.wrapping_sub(base) as usize;
    let data=&p[l.data..];
    if off>=prefix || data.len()<=TCP_CHUNK {return vec![];}
    let prefix_here=(prefix-off).min(data.len());
    if prefix_here<=TCP_CHUNK{return vec![];}
    let mut pieces=Vec::new();
    let mut start=0;
    while start<data.len(){
        let end=if start<prefix_here{(start+TCP_CHUNK).min(prefix_here)}else{data.len()};
        let mut segment=p[..l.data].to_vec();
        segment.extend_from_slice(&data[start..end]);
        let len=segment.len();
        if l.v6 {segment[4..6].copy_from_slice(&((len-40) as u16).to_be_bytes());}
        else {segment[2..4].copy_from_slice(&(len as u16).to_be_bytes());}
        segment[l.tcp+4..l.tcp+8].copy_from_slice(&l.seq.wrapping_add(start as u32).to_be_bytes());
        // PSH belongs on the final piece; CWR belongs on the first piece.
        if end<data.len(){segment[l.tcp+13]&=!0x08;}
        if start>0{segment[l.tcp+13]&=!0x80;}
        pieces.push(segment);
        start=end;
    }
    pieces
}
fn filter(local:SocketAddr,peer:SocketAddr)->Result<String,String>{
    let addr=match (local,peer){
        (SocketAddr::V4(l),SocketAddr::V4(p))=>format!("ip and ip.SrcAddr == {} and ip.DstAddr == {}",l.ip(),p.ip()),
        (SocketAddr::V6(l),SocketAddr::V6(p)) if l.ip().to_ipv4_mapped().is_none() && p.ip().to_ipv4_mapped().is_none()=>format!("ipv6 and ipv6.SrcAddr == {} and ipv6.DstAddr == {}",l.ip(),p.ip()),
        _=>return Err("DoubleSplit: unsupported address family".into()),
    };
    Ok(format!("outbound and !loopback and !impostor and tcp and tcp.PayloadLength > 0 and {addr} and tcp.SrcPort == {} and tcp.DstPort == {}",local.port(),peer.port()))
}

#[cfg(all(windows,target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{ffi::{c_void,CString},os::windows::ffi::OsStrExt,sync::Mutex,thread::JoinHandle};
    type Handle=*mut c_void;
    #[repr(C,align(8))]
    #[derive(Clone,Copy)]
    struct Address([u8;80]);
    type Open=unsafe extern "C" fn(*const i8,u32,i16,u64)->Handle;
    type Recv=unsafe extern "C" fn(Handle,*mut c_void,u32,*mut u32,*mut Address)->i32;
    type SendPacket=unsafe extern "C" fn(Handle,*const c_void,u32,*mut u32,*const Address)->i32;
    type Shutdown=unsafe extern "C" fn(Handle,u32)->i32;
    type Close=unsafe extern "C" fn(Handle)->i32;
    type Checksums=unsafe extern "C" fn(*mut c_void,u32,*mut Address,u64)->u32;
    #[link(name="kernel32")]
    extern "system"{
        fn LoadLibraryExW(name:*const u16,file:Handle,flags:u32)->Handle;
        fn GetProcAddress(module:Handle,name:*const u8)->*mut c_void;
        fn FreeLibrary(module:Handle)->i32;
    }
    struct Module(usize);
    impl Drop for Module{fn drop(&mut self){unsafe{FreeLibrary(self.0 as Handle);}}}
    struct Api{_module:Module,open:Open,recv:Recv,send:SendPacket,shutdown:Shutdown,close:Close,checksums:Checksums}
    impl Api{
        fn load()->Result<Self,String>{
            let exe=std::env::current_exe().map_err(|e|e.to_string())?;
            let path=exe.parent().ok_or("TGU folder missing")?.join("dpi/windows/WinDivert.dll");
            let wide:Vec<u16>=path.as_os_str().encode_wide().chain(Some(0)).collect();
            unsafe{
                let h=LoadLibraryExW(wide.as_ptr(),std::ptr::null_mut(),0x100|0x800);
                if h.is_null(){return Err(format!("WinDivert.dll: {}",std::io::Error::last_os_error()));}
                let module=Module(h as usize);
                macro_rules! symbol {($name:literal,$ty:ty)=>{{
                    let p=GetProcAddress(h,concat!($name,"\0").as_ptr());
                    if p.is_null(){return Err(format!("Missing WinDivert API: {}",$name));}
                    std::mem::transmute::<*mut c_void,$ty>(p)
                }}}
                Ok(Self{_module:module,open:symbol!("WinDivertOpen",Open),recv:symbol!("WinDivertRecv",Recv),send:symbol!("WinDivertSend",SendPacket),shutdown:symbol!("WinDivertShutdown",Shutdown),close:symbol!("WinDivertClose",Close),checksums:symbol!("WinDivertHelperCalcChecksums",Checksums)})
            }
        }
        fn send(&self,h:usize,p:&mut[u8],mut a:Address)->bool{
            unsafe{
                if (self.checksums)(p.as_mut_ptr().cast(),p.len() as u32,&mut a,0)==0{return false;}
                let mut n=0;
                (self.send)(h as Handle,p.as_ptr().cast(),p.len() as u32,&mut n,&a)!=0 && n as usize==p.len()
            }
        }
    }
    pub struct Guard { api:Arc<Api>, handle:Arc<Mutex<Option<usize>>>, thread:Option<JoinHandle<()>>, stats:Arc<PacketStats> }
    impl Guard{
        pub fn start(local:SocketAddr,peer:SocketAddr,prefix:usize,stats:Arc<PacketStats>)->Result<Self,String>{
            stats.attempts.fetch_add(1,Ordering::Relaxed);
            let result=Self::open(local,peer,prefix,stats.clone());
            if result.is_err(){stats.setup_errors.fetch_add(1,Ordering::Relaxed);}
            result
        }
        fn open(local:SocketAddr,peer:SocketAddr,prefix:usize,stats:Arc<PacketStats>)->Result<Self,String>{
            if prefix==0 || prefix>65575{return Err("DoubleSplit: invalid prefix length".into());}
            let f=CString::new(filter(local,peer)?).map_err(|e|e.to_string())?;
            let api=Arc::new(Api::load()?);
            // Capture only this connected proxy socket, after its SYN exchange.
            let h=unsafe{(api.open)(f.as_ptr(),0,0,0)};
            if h.is_null() || h as isize == -1{return Err(format!("WinDivertOpen (DoubleSplit): {}. Запусти TGU от имени администратора.",std::io::Error::last_os_error()));}
            let h=h as usize;
            let shared=Arc::new(Mutex::new(Some(h)));
            let thread_api=api.clone();let thread_handle=shared.clone();let s=stats.clone();
            let worker=std::thread::Builder::new().name("rnmd-double-split".into()).stack_size(256*1024).spawn(move||{
                let mut buf=vec![0u8;65575];let mut base=None;let mut disabled=false;
                loop{
                    let mut addr=Address([0;80]);let mut n=0u32;
                    let ok=unsafe{(thread_api.recv)(h as Handle,buf.as_mut_ptr().cast(),buf.len() as u32,&mut n,&mut addr)};
                    if ok==0{
                        if std::io::Error::last_os_error().raw_os_error()!=Some(232){s.errors.fetch_add(1,Ordering::Relaxed);}
                        break;
                    }
                    if n as usize>buf.len(){s.errors.fetch_add(1,Ordering::Relaxed);break;}
                    let p=&mut buf[..n as usize];
                    s.captured.fetch_add(1,Ordering::Relaxed);
                    let pieces=if !disabled {
                        if let Some(l)=layout(p){
                            s.max_payload.fetch_max((p.len()-l.data) as u64,Ordering::Relaxed);
                            let first=*base.get_or_insert(l.seq);
                            split_packet(p,l,first,prefix)
                        }else{
                            s.unsupported.fetch_add(1,Ordering::Relaxed);
                            if base.is_none(){disabled=true;}
                            vec![]
                        }
                    }else{vec![]};
                    if pieces.is_empty(){
                        if thread_api.send(h,p,addr){s.passed.fetch_add(1,Ordering::Relaxed);}
                        else{s.errors.fetch_add(1,Ordering::Relaxed);break;}
                        continue;
                    }
                    let mut ok=true;
                    for mut piece in pieces{
                        if !thread_api.send(h,&mut piece,addr){s.errors.fetch_add(1,Ordering::Relaxed);ok=false;break;}
                        s.segments.fetch_add(1,Ordering::Relaxed);
                    }
                    if ok{s.split.fetch_add(1,Ordering::Relaxed);}
                    else{
                        // A partial send may have delivered identical bytes; retransmit
                        // the original packet rather than silently dropping the stream.
                        if thread_api.send(h,p,addr){s.passed.fetch_add(1,Ordering::Relaxed);}
                        else{s.errors.fetch_add(1,Ordering::Relaxed);break;}
                    }
                }
                if let Ok(mut slot)=thread_handle.lock(){
                    if let Some(raw)=slot.take(){unsafe{(thread_api.close)(raw as Handle);}}
                }
            });
            let thread=match worker{
                Ok(t)=>t,
                Err(e)=>{unsafe{(api.close)(h as Handle);}return Err(e.to_string());}
            };
            stats.flows.fetch_add(1,Ordering::Relaxed);
            Ok(Self{api,handle:shared,thread:Some(thread),stats})
        }
    }
    impl Drop for Guard{
        fn drop(&mut self){
            // Stop queuing new packets; worker drains already queued packets and closes.
            if let Ok(mut slot)=self.handle.lock(){
                if let Some(raw)=*slot{
                    if unsafe{(self.api.shutdown)(raw as Handle,1)}==0 {
                        self.stats.errors.fetch_add(1,Ordering::Relaxed);
                        unsafe{(self.api.close)(raw as Handle);}
                        *slot=None;
                    }
                }
            }
            if let Some(t)=self.thread.take(){if t.join().is_err(){self.stats.errors.fetch_add(1,Ordering::Relaxed);}}
        }
    }
}
#[cfg(all(windows,target_arch="x86_64"))]
pub use native::Guard;
#[cfg(not(all(windows,target_arch="x86_64")))]
pub struct Guard;
#[cfg(not(all(windows,target_arch="x86_64")))]
impl Guard{
    pub fn start(_:SocketAddr,_:SocketAddr,_:usize,_:Arc<PacketStats>)->Result<Self,String>{Err("DoubleSplit requires Windows x64".into())}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn packet(v6:bool,seq:u32,len:usize)->Vec<u8>{
        let tcp=if v6{40}else{20};let mut p=vec![0u8;tcp+20];
        p[0]=if v6{0x60}else{0x45};
        p[tcp+4..tcp+8].copy_from_slice(&seq.to_be_bytes());
        p[tcp+12]=0x50;p[tcp+13]=0x98;
        p.extend((0..len).map(|i|(i%251) as u8));
        let n=p.len();
        if v6{p[6]=6;p[4..6].copy_from_slice(&((n-40) as u16).to_be_bytes());}
        else{p[9]=6;p[6]=0x40;p[2..4].copy_from_slice(&(n as u16).to_be_bytes());}
        p
    }
    #[test]fn segment_preserves_bytes_and_sequence(){
        for v6 in [false,true]{
            let seq=u32::MAX-30;
            let p=packet(v6,seq,200);
            let l=layout(&p).unwrap();let parts=split_packet(&p,l,seq,200);
            assert_eq!(parts.len(),4);
            let mut off=0;let mut recovered=Vec::new();
            for(i,s)in parts.iter().enumerate(){
                let x=layout(s).unwrap();
                assert_eq!(x.seq,seq.wrapping_add(off as u32));
                assert_eq!(s[x.tcp+13]&8,if i==3{8}else{0});
                assert_eq!(s[x.tcp+13]&128,if i==0{128}else{0});
                assert!(s.len()-x.data<=TCP_CHUNK);
                recovered.extend_from_slice(&s[x.data..]);off+=s.len()-x.data;
            }
            assert_eq!(recovered,p[l.data..]);
        }
    }
    #[test]fn prefix_and_retransmission(){
        let p=packet(false,1064,200);let l=layout(&p).unwrap();
        let a=split_packet(&p,l,1000,192);
        assert_eq!(a.len(),3);
        assert_eq!(a.iter().map(|x|x.len()-40).collect::<Vec<_>>(),vec![64,64,72]);
        assert_eq!(a,split_packet(&p,l,1000,192));
        assert!(split_packet(&p,l,1000,64).is_empty());
    }
    #[test]fn unsupported_packets_are_not_split(){
        let mut p=packet(false,1,128);p[6]=0;assert!(layout(&p).is_none());
        let mut p=packet(false,1,128);p[33]|=2;assert!(layout(&p).is_none());
        let mut p=packet(true,1,128);p[6]=0;assert!(layout(&p).is_none());
    }
    #[test]fn filter_exact_tuple(){
        let f=filter("192.0.2.1:49123".parse().unwrap(),"198.51.100.2:443".parse().unwrap()).unwrap();
        assert!(f.contains("ip.SrcAddr == 192.0.2.1"));assert!(f.contains("tcp.SrcPort == 49123"));assert!(f.contains("ip.DstAddr == 198.51.100.2"));
    }
}
