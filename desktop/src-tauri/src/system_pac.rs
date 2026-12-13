//! Opt-in per-user LAN PAC via WinINet. Restore only our own settings.
use std::sync::{Arc, Mutex};
use tauri::AppHandle;

pub type Note = Arc<Mutex<String>>;
fn note(n: &Note, s: String) { if let Ok(mut v)=n.lock(){*v=s;} }

#[cfg(windows)]
mod platform {
    use super::*;
    use fs2::FileExt;
    use serde::{Deserialize,Serialize};
    use std::{ffi::c_void,fs::{self,File,OpenOptions},io::{self,Write},path::PathBuf,ptr};
    use tauri::Manager;

    const PER_CONNECTION:u32=75;
    const SETTINGS_CHANGED:u32=39;
    const REFRESH:u32=37;
    const FLAGS:u32=1;
    const AUTOCONFIG_URL:u32=4;
    const FLAGS_UI:u32=10;
    const DIRECT:u32=1;
    const PROXY:u32=2;
    const AUTO_URL:u32=4;
    const AUTO_DETECT:u32=8;
    const OWN_FLAGS:u32=DIRECT|AUTO_URL;
    const URL_PREFIX:&str="http://127.0.0.1:18439/proxy.pac?rnmd=";

    #[repr(C)]
    union Value { number:u32, string:*mut u16, filetime:[u32;2] }
    #[repr(C)]
    struct OptionW { option:u32,value:Value }
    #[repr(C)]
    struct ListW { size:u32,connection:*mut u16,count:u32,error:u32,options:*mut OptionW }
    #[link(name="wininet")]
    extern "system" {
        fn InternetQueryOptionW(handle:*mut c_void,option:u32,buffer:*mut c_void,len:*mut u32)->i32;
        fn InternetSetOptionW(handle:*mut c_void,option:u32,buffer:*mut c_void,len:u32)->i32;
    }
    #[link(name="kernel32")]
    extern "system" { fn GlobalFree(mem:*mut c_void)->*mut c_void; }

    #[derive(Debug,Clone,PartialEq,Eq,Serialize,Deserialize)]
    struct Config { flags:u32,url:String }
    #[derive(Debug,Serialize,Deserialize)]
    struct Journal { previous:Config, own:Config }

    fn list(options:&mut [OptionW])->ListW {
        ListW{size:std::mem::size_of::<ListW>() as u32,connection:ptr::null_mut(),
            count:options.len() as u32,error:0,options:options.as_mut_ptr()}
    }
    fn query_with(flag:u32)->Result<Config,String>{
        let mut options=[
            OptionW{option:flag,value:Value{number:0}},
            OptionW{option:AUTOCONFIG_URL,value:Value{string:ptr::null_mut()}},
        ];
        let mut list=list(&mut options);let mut len=list.size;
        unsafe{
            let ok=InternetQueryOptionW(ptr::null_mut(),PER_CONNECTION,(&mut list as *mut ListW).cast(),&mut len);
            let error=io::Error::last_os_error();
            let raw=options[1].value.string;
            let url=if raw.is_null(){String::new()}else{
                let mut n=0usize;
                while *raw.add(n)!=0 {n+=1;}
                let s=String::from_utf16_lossy(std::slice::from_raw_parts(raw,n));
                GlobalFree(raw.cast());
                s
            };
            if ok==0{return Err(format!("WinINet query: {error} (option {})",list.error));}
            Ok(Config{flags:options[0].value.number,url})
        }
    }
    fn query()->Result<Config,String>{query_with(FLAGS_UI).or_else(|_|query_with(FLAGS))}
    fn apply(c:&Config)->Result<(),String>{
        let mut url:Vec<u16>=c.url.encode_utf16().chain(Some(0)).collect();
        let mut options=[
            OptionW{option:FLAGS,value:Value{number:c.flags}},
            OptionW{option:AUTOCONFIG_URL,value:Value{string:url.as_mut_ptr()}},
        ];
        let mut list=list(&mut options);
        unsafe{
            if InternetSetOptionW(ptr::null_mut(),PER_CONNECTION,(&mut list as *mut ListW).cast(),list.size)==0 {
                return Err(format!("WinINet set: {} (option {})",io::Error::last_os_error(),list.error));
            }
            // Refresh WinINet clients; other clients may require reconnection.
            let changed=InternetSetOptionW(ptr::null_mut(),SETTINGS_CHANGED,ptr::null_mut(),0);
            let refreshed=InternetSetOptionW(ptr::null_mut(),REFRESH,ptr::null_mut(),0);
            if changed==0 || refreshed==0{return Err("Настройки записаны, но WinINet не подтвердил обновление.".into());}
        }
        Ok(())
    }
    struct Storage { file:PathBuf,_lock:File }
    impl Storage {
        fn open(app:&AppHandle)->Result<Self,String>{
            let dir=app.path().app_data_dir().map_err(|e|e.to_string())?;
            fs::create_dir_all(&dir).map_err(|e|e.to_string())?;
            let lock=OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join("system-pac.lock")).map_err(|e|e.to_string())?;
            lock.try_lock_exclusive().map_err(|_|"Системный PAC уже управляется другим экземпляром TGU.".to_string())?;
            Ok(Self{file:dir.join("system-pac-recovery.json"),_lock:lock})
        }
        fn save(&self,j:&Journal)->Result<(),String>{
            let bytes=serde_json::to_vec(j).map_err(|e|e.to_string())?;
            let mut f=OpenOptions::new().write(true).create_new(true).open(&self.file).map_err(|e|e.to_string())?;
            f.write_all(&bytes).and_then(|_|f.sync_all()).map_err(|e|e.to_string())
        }
        fn clear(&self)->Result<(),String>{
            match fs::remove_file(&self.file){Ok(())=>Ok(()),Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(()),Err(e)=>Err(e.to_string())}
        }
        fn recover(&self)->Result<String,String>{
            let b=match fs::read(&self.file){
                Ok(b)=>b,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok("Нет сохранённых изменений PAC.".into()),
                Err(e)=>return Err(e.to_string())
            };
            let j:Journal=serde_json::from_slice(&b).map_err(|_|"Журнал восстановления PAC повреждён; проверь сценарий прокси Windows вручную.".to_string())?;
            if !valid_journal(&j){return Err("Некорректный журнал PAC; автоматическое восстановление отменено.".into());}
            let current=query()?;
            if current==j.own {
                apply(&j.previous)?;
                if query()?!=j.previous{return Err("Windows не подтвердила восстановление PAC.".into());}
                self.clear()?;
                Ok("Прежние настройки прокси восстановлены.".into())
            }else if current==j.previous {
                self.clear()?;
                Ok("Прежние настройки уже действуют.".into())
            }else if current.url==j.own.url && current.flags&AUTO_URL!=0 {
                Err("Настройки PAC изменились извне. TGU не перезаписывает их; проверь сценарий Windows вручную.".into())
            }else{
                self.clear()?;
                Ok("Прокси изменён другим приложением; настройки оставлены без изменений.".into())
            }
        }
    }
    fn valid_journal(j:&Journal)->bool{
        j.own.flags==OWN_FLAGS && j.own.url.strip_prefix(URL_PREFIX).is_some_and(|s|s.len()==16 && s.bytes().all(|b|b.is_ascii_hexdigit()))
            && j.previous.flags&!(DIRECT|AUTO_DETECT)==0 && !j.previous.url.contains('\0')
    }
    fn eligible(c:&Config)->bool{c.flags&!(DIRECT|AUTO_DETECT)==0}
    pub struct Guard { storage:Storage, own:Config, status:Note }
    impl Guard{
        pub fn enable(app:&AppHandle,status:Note)->Result<Self,String>{
            let storage=Storage::open(app)?;
            storage.recover()?;
            let previous=query()?;
            if !eligible(&previous){
                return Err("В Windows уже включён ручной прокси или PAC (INCY/Happ и др.). Выключи его перед тестом; TGU не перезаписывает чужие настройки.".into());
            }
            let own=Config{flags:OWN_FLAGS,url:format!("{URL_PREFIX}{:016x}",rand::random::<u64>())};
            storage.save(&Journal{previous:previous.clone(),own:own.clone()})?;
            // Check again immediately before changing user settings.
            if query()?!=previous{storage.clear()?;return Err("Прокси изменился перед запуском. Попробуй снова.".into());}
            let guard=Self{storage,own,status};
            apply(&guard.own)?;
            if query()?!=guard.own{return Err("Windows не подтвердила включение системного PAC.".into());}
            note(&guard.status,"Системный PAC активен.".into());
            Ok(guard)
        }
        pub fn still_owned(&self)->Result<bool,String>{Ok(query()?==self.own)}
    }
    impl Drop for Guard{
        fn drop(&mut self){
            let result=self.storage.recover().unwrap_or_else(|e|format!("Ошибка восстановления PAC: {e}"));
            note(&self.status,result);
        }
    }
    pub fn recover(app:&AppHandle)->Result<String,String>{Storage::open(app)?.recover()}

    #[cfg(test)]
    mod tests{
        use super::*;
        #[test]fn refuses_active_proxy(){
            for flags in [PROXY,DIRECT|PROXY,AUTO_URL,DIRECT|AUTO_URL,0x100]{
                assert!(!eligible(&Config{flags,url:String::new()}));
            }
            assert!(eligible(&Config{flags:DIRECT|AUTO_DETECT,url:String::new()}));
        }
        #[test]fn validates_own_marker(){
            let mut j=Journal{previous:Config{flags:DIRECT|AUTO_DETECT,url:String::new()},own:Config{flags:OWN_FLAGS,url:format!("{URL_PREFIX}0123456789abcdef")}};
            assert!(valid_journal(&j));
            j.previous.flags=PROXY;assert!(!valid_journal(&j));
            j.previous.flags=DIRECT;j.own.url="http://example.com".into();assert!(!valid_journal(&j));
        }
    }
}

#[cfg(windows)]
pub use platform::Guard;
#[cfg(not(windows))]
pub struct Guard;
#[cfg(not(windows))]
impl Guard{
    pub fn enable(_: &AppHandle,_:Note)->Result<Self,String>{Err("Системный PAC доступен только на Windows.".into())}
    pub fn still_owned(&self)->Result<bool,String>{Ok(false)}
}
pub fn recover(app:&AppHandle)->String{
    #[cfg(windows)]
    {platform::recover(app).unwrap_or_else(|e|format!("Восстановление PAC: {e}"))}
    #[cfg(not(windows))]
    {let _=app;"Системный PAC не поддерживается.".into()}
}
#[derive(Default)]
pub struct RecoveryStatus(pub Mutex<String>);
#[tauri::command]
pub fn dpi_pac_recovery(app:AppHandle)->String{
    use tauri::Manager;
    app.state::<RecoveryStatus>().0.lock().map(|s|s.clone()).unwrap_or_default()
}
