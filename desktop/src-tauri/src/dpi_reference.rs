//! Optional, locally installed upstream reference engine for a bounded Windows lab.
//! No downloading or elevation from the application; no arbitrary command arguments.
use serde::Serialize;
use std::{path::PathBuf, sync::{Arc, Mutex as StdMutex}, time::{Duration,Instant}};
use tauri::{AppHandle,Manager};
use tokio::{sync::Mutex,task::JoinHandle};
pub(crate) static MODE_LOCK: Mutex<()> = Mutex::const_new(());

const BUNDLE: &str = "12ca9245f2bac518ad412268e1387698f12e89d5";
const HOSTS: &str = "youtube.com\ngooglevideo.com\nytimg.com\nyoutu.be\nyoutubei.googleapis.com\nyoutube.googleapis.com\ndiscord.com\ndiscordapp.com\ndiscordapp.net\ndiscord.gg\ndiscord.media\n";
const FILES: &[(&str,&str)] = &[
    ("winws2.exe","80a290d9ceebca5e07a1837504e04027144fcec8"),
    ("WinDivert.dll","2c55eeb6921351a6cad292a900f4b8d7d41c4bcc"),
    ("WinDivert64.sys","218ccaf423ef0a67696226f9ef3a09149e4441d0"),
    ("cygwin1.dll","1bb2e05c6d5458ad7987859a17172b635e87b9c5"),
    ("lua/zapret-lib.lua","b64fd4f06f5e5b4a2958570486d31c3b2008e6d6"),
    ("lua/zapret-antidpi.lua","c4936fd475684fb34042dc3ab4949faf2f8d3506"),
];
#[derive(Clone,Copy,Serialize)]
struct Profile { id:&'static str, label:&'static str, description:&'static str, #[serde(skip)] steps:&'static [&'static str] }
const PROFILES:&[Profile]=&[
    Profile{id:"multisplit",label:"MultiSplit",description:"Сегментация TCP",steps:&["multisplit:pos=1,midsld"]},
    Profile{id:"multidisorder",label:"MultiDisorder",description:"Обратный порядок сегментов",steps:&["multidisorder:pos=1,midsld"]},
    Profile{id:"fake",label:"Fake",description:"Отдельный пробный профиль",steps:&["fake:blob=fake_default_tls:tcp_md5"]},
    Profile{id:"fakedsplit",label:"FakeDsplit",description:"Комбинированная сегментация",steps:&["fakedsplit:pos=midsld:tcp_md5"]},
    Profile{id:"fakeddisorder",label:"FakeDdisorder",description:"Комбинированная перестановка",steps:&["fakeddisorder:pos=midsld:tcp_md5"]},
    Profile{id:"hostfakesplit",label:"HostFakeSplit",description:"Специализированный TLS-профиль",steps:&["hostfakesplit:tcp_md5"]},
    Profile{id:"fake_multi",label:"Fake + MultiDisorder",description:"Комбинация двух методов",steps:&["fake:blob=fake_default_tls:tcp_md5","multidisorder:pos=1,midsld"]},
];
fn profile(id:&str)->Result<Profile,String> { PROFILES.iter().copied().find(|p|p.id==id).ok_or_else(||"Неизвестный профиль.".into()) }
fn source_dir()->Result<PathBuf,String> {
    let exe=std::env::current_exe().map_err(|e|e.to_string())?;
    Ok(exe.parent().ok_or("Не найдена папка TGU")?.join("dpi").join("reference").join("zapret-winws"))
}
fn git_blob_sha(bytes:&[u8])->String {
    use sha1::{Digest,Sha1};
    let mut h=Sha1::new();
    h.update(format!("blob {}\0",bytes.len()).as_bytes());
    h.update(bytes);
    format!("{:x}",h.finalize())
}
fn files_present(dir:&std::path::Path)->bool { FILES.iter().all(|(p,_)|dir.join(p).is_file()) }
fn args(p:Profile)->Vec<String> {
    let mut a=["--wf-tcp-out=443","--lua-init=@lua/zapret-lib.lua","--lua-init=@lua/zapret-antidpi.lua","--filter-tcp=443","--filter-l7=tls","--hostlist=targets.txt","--out-range=-d10","--payload=tls_client_hello"].iter().map(|s|s.to_string()).collect::<Vec<_>>();
    a.extend(p.steps.iter().map(|s|format!("--lua-desync={s}")));
    a
}
#[derive(Clone,Default)]
struct ResultState { message:String, exit_code:Option<i32>, output:String }
struct Running { job:JoinHandle<()>, profile:String, result:Arc<StdMutex<ResultState>> }
#[derive(Default)]
pub struct ReferenceState(Mutex<Option<Running>>);
impl ReferenceState {
    pub(crate) async fn active(&self)->bool { self.0.lock().await.as_ref().is_some_and(|r|!r.job.is_finished()) }
    pub async fn stop(&self) {
        let mut state=self.0.lock().await;
        if let Some(r)=state.as_mut() {
            if !r.job.is_finished() {
                if let Ok(mut s)=r.result.lock(){s.message="Остановлено.".into();}
                r.job.abort();
                let _=(&mut r.job).await;
            }
        }
    }
}
#[derive(Serialize)]
pub struct ReferenceStatus {
    active:bool, available:bool, directory:String, bundle:&'static str,
    profiles:Vec<Profile>, strategy:Option<String>, message:String,
    exit_code:Option<i32>, output:String,
}
fn snapshot(r:Option<&Running>)->ReferenceStatus {
    let dir=source_dir().unwrap_or_default();
    let result=r.and_then(|r|r.result.lock().ok().map(|s|s.clone())).unwrap_or_default();
    ReferenceStatus {
        active:r.is_some_and(|r|!r.job.is_finished()),
        available:files_present(&dir),directory:dir.display().to_string(),bundle:BUNDLE,
        profiles:PROFILES.to_vec(),strategy:r.map(|r|r.profile.clone()),
        message:if result.message.is_empty() {"Эталонный движок остановлен.".into()}else{result.message},
        exit_code:result.exit_code,output:result.output,
    }
}

#[cfg(all(windows,target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,io::{Read,Seek,SeekFrom},os::windows::{io::AsRawHandle,process::CommandExt},process::{Child,Command,Stdio}};
    use windows_sys::Win32::{Foundation::CloseHandle,System::{JobObjects::{CreateJobObjectW,SetInformationJobObject,AssignProcessToJobObject,JobObjectExtendedLimitInformation,JOBOBJECT_EXTENDED_LIMIT_INFORMATION,JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE},Threading::CREATE_NO_WINDOW}};
    struct Job(usize);
    impl Drop for Job { fn drop(&mut self){unsafe{CloseHandle(self.0 as _);}} }
    impl Job {
        fn new()->Result<Self,String>{
            unsafe {
                let h=CreateJobObjectW(std::ptr::null(),std::ptr::null());
                if h.is_null(){return Err(format!("Job Object: {}",std::io::Error::last_os_error()));}
                let job=Self(h as usize);
                let mut info:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(h,JobObjectExtendedLimitInformation,&info as *const _ as _,std::mem::size_of_val(&info) as u32)==0 {
                    return Err(format!("Job Object limits: {}",std::io::Error::last_os_error()));
                }
                Ok(job)
            }
        }
        fn attach(&self,child:&Child)->Result<(),String>{
            if unsafe{AssignProcessToJobObject(self.0 as _,child.as_raw_handle() as _)}==0 {
                Err(format!("Job Object attach: {}",std::io::Error::last_os_error()))
            } else {Ok(())}
        }
    }
    struct WorkDir(PathBuf);
    impl Drop for WorkDir { fn drop(&mut self){let _=fs::remove_dir_all(&self.0);} }
    pub struct Worker { child:Child, _job:Job, dir:WorkDir }
    impl Drop for Worker {
        fn drop(&mut self){let _=self.child.kill();let _=self.child.wait();}
    }
    impl Worker {
        pub fn launch(p:Profile)->Result<Self,String>{
            let source=source_dir()?;
            if !files_present(&source) {
                return Err("Не найден эталонный пакет. Распакуй официальный архив в dpi/reference; см. WINDOWS_DPI_LAB.md.".into());
            }
            // Fresh directory with only pinned files; do not execute external scripts or custom profiles.
            let dir=WorkDir(std::env::temp_dir().join(format!("tgu-ref-{:016x}",rand::random::<u64>())));
            fs::create_dir(&dir.0).map_err(|e|e.to_string())?;
            for &(rel,expected) in FILES {
                let path=source.join(rel);
                let meta=fs::metadata(&path).map_err(|e|format!("{rel}: {e}"))?;
                if !meta.is_file() || meta.len()>16*1024*1024 {return Err(format!("Недопустимый файл: {rel}"));}
                let bytes=fs::read(&path).map_err(|e|format!("{rel}: {e}"))?;
                if git_blob_sha(&bytes)!=expected {return Err(format!("Файл не соответствует закреплённому upstream: {rel}"));}
                let dest=dir.0.join(rel);
                fs::create_dir_all(dest.parent().ok_or("Некорректный путь")?).map_err(|e|e.to_string())?;
                fs::write(dest,bytes).map_err(|e|e.to_string())?;
            }
            fs::write(dir.0.join("targets.txt"),HOSTS).map_err(|e|e.to_string())?;
            let log=fs::File::create(dir.0.join("runtime.log")).map_err(|e|e.to_string())?;
            let errlog=log.try_clone().map_err(|e|e.to_string())?;
            let job=Job::new()?;
            let mut command=Command::new(dir.0.join("winws2.exe"));
            command.current_dir(&dir.0).args(args(p)).stdin(Stdio::null()).stdout(Stdio::from(log)).stderr(Stdio::from(errlog)).creation_flags(CREATE_NO_WINDOW);
            // Restrict inherited DLL search PATH, retain Windows and temp directories.
            if let Some(root)=std::env::var_os("SystemRoot") {command.env("PATH",PathBuf::from(root).join("System32"));}
            let mut child=command.spawn().map_err(|e|format!("winws2: {e}. Для теста нужны права администратора."))?;
            if let Err(e)=job.attach(&child){let _=child.kill();let _=child.wait();return Err(e);}
            Ok(Self{child,_job:job,dir})
        }
        pub fn try_exit(&mut self)->Result<Option<Option<i32>>,String>{
            self.child.try_wait().map(|v|v.map(|s|s.code())).map_err(|e|e.to_string())
        }
        pub fn tail(&self)->String{
            let Ok(mut f)=fs::File::open(self.dir.0.join("runtime.log"))else{return String::new()};
            let len=f.metadata().map(|m|m.len()).unwrap_or(0);
            let _=f.seek(SeekFrom::Start(len.saturating_sub(4096)));
            let mut b=Vec::new();let _=f.take(4096).read_to_end(&mut b);
            String::from_utf8_lossy(&b).into_owned()
        }
    }
}

#[tauri::command]
pub async fn dpi_reference_status(app:AppHandle)->ReferenceStatus{
    let state=app.state::<ReferenceState>();
    let r=state.0.lock().await;
    snapshot(r.as_ref())
}
#[tauri::command]
pub async fn dpi_reference_stop(app:AppHandle)->ReferenceStatus{
    app.state::<ReferenceState>().stop().await;
    dpi_reference_status(app).await
}
#[tauri::command]
pub async fn dpi_reference_start(app:AppHandle,strategy:String)->Result<ReferenceStatus,String>{
    #[cfg(not(all(windows,target_arch="x86_64")))]
    {let _=(app,strategy);Err("Требуется Windows x64.".into())}
    #[cfg(all(windows,target_arch="x86_64"))]
    {
        let _mode=MODE_LOCK.lock().await;
        let p=profile(&strategy)?;
        if app.state::<crate::dpi_lab::LabState>().active().await{return Err("Сначала выключи TLS Lab.".into());}
        let state=app.state::<ReferenceState>();
        let mut r=state.0.lock().await;
        if r.as_ref().is_some_and(|r|!r.job.is_finished()){return Err("Сначала останови текущий профиль.".into());}
        let owner=crate::dpi_lab::authorized(&app,None).await?;
        let mut worker=tokio::task::spawn_blocking(move||native::Worker::launch(p)).await.map_err(|e|e.to_string())??;
        tokio::time::sleep(Duration::from_millis(700)).await;
        if let Some(code)=worker.try_exit()?{return Err(format!("winws2 завершился: {code:?}\n{}",worker.tail()));}
        let result=Arc::new(StdMutex::new(ResultState{message:"Процесс запущен. Эффективность ещё не проверена.".into(),output:worker.tail(),exit_code:None}));
        let copy=result.clone();let task_app=app.clone();
        let job=tokio::spawn(async move {
            let mut next=Instant::now()+Duration::from_secs(60);
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let exit=worker.try_exit();
                if let Ok(mut s)=copy.lock(){
                    s.output=worker.tail();
                    match exit {
                        Ok(Some(code))=>{s.exit_code=code;s.message="winws2 завершился.".into();break;}
                        Err(e)=>{s.message=e;break;}
                        Ok(None)=>{}
                    }
                }
                if Instant::now()>=next {
                    if !matches!(tokio::time::timeout(Duration::from_secs(25),crate::dpi_lab::authorized(&task_app,Some(&owner))).await,Ok(Ok(_))){
                        if let Ok(mut s)=copy.lock(){s.message="Остановлено: не удалось подтвердить TGU+.".into();}
                        break;
                    }
                    next=Instant::now()+Duration::from_secs(60);
                }
            }
        });
        *r=Some(Running{job,profile:strategy,result});
        Ok(snapshot(r.as_ref()))
    }
}

#[derive(Serialize)]
pub struct HttpsCheck { name:String, elapsed_ms:u64, http_status:Option<u16>, error:Option<String> }
async fn https_check(http:reqwest::Client,name:&str,url:&str)->HttpsCheck{
    let start=Instant::now();
    let (http_status,error)=match http.get(url).send().await {
        Ok(resp)=>(Some(resp.status().as_u16()),None),
        Err(e)=>(None,Some(if e.is_timeout(){"Timeout".into()}else if e.is_connect(){format!("Connect/TLS: {e}")}else{e.to_string()})),
    };
    HttpsCheck{name:name.into(),elapsed_ms:start.elapsed().as_millis() as u64,http_status,error}
}
#[tauri::command]
pub async fn dpi_reference_check(app:AppHandle)->Result<Vec<HttpsCheck>,String>{
    let _mode=MODE_LOCK.lock().await;
    crate::dpi_lab::authorized(&app,None).await?;
    if app.state::<crate::dpi_lab::LabState>().active().await{return Err("Для сравнения пакетных профилей останови TLS Lab.".into());}
    let http=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(12)).build().map_err(|e|e.to_string())?;
    let (control,yt,dc)=tokio::join!(https_check(http.clone(),"Control","https://example.com/"),https_check(http.clone(),"YouTube","https://www.youtube.com/"),https_check(http,"Discord","https://discord.com/"));
    Ok(vec![control,yt,dc])
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn known_git_blob(){assert_eq!(git_blob_sha(b"hello\n"),"ce013625030ba8dba906f756967f9e9ca394464a");}
    #[test]fn only_known_profiles_and_scope(){
        assert!(profile("unknown").is_err());
        for p in PROFILES {
            let a=args(*p);
            assert!(a.contains(&"--hostlist=targets.txt".into()));
            assert!(a.contains(&"--filter-tcp=443".into()));
            assert!(a.contains(&"--payload=tls_client_hello".into()));
        }
        assert!(!HOSTS.contains("example.com"));
        assert!(!HOSTS.contains("supabase"));
    }
}
