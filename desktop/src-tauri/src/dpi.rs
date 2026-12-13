//! Stage 1: non-intercepting WinDivert driver smoke test.
//! The false filter matches no packets. No receive/send functions are loaded.
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

#[derive(Debug, Clone, Serialize)]
pub struct DpiProbeStatus {
    pub platform: String,
    pub status: String,
    pub windivert_dll_found: bool,
    pub windivert_driver_found: bool,
    pub driver_opened: bool,
    pub resource_directory: String,
    pub win32_error: Option<i32>,
    pub message: String,
}

fn components(root: &Path) -> (bool, bool) {
    (root.join("WinDivert.dll").is_file(), root.join("WinDivert64.sys").is_file())
}

fn runtime_directory() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let parent = exe.parent().ok_or("Не найдена папка приложения")?;
    Ok(parent.join("dpi").join("windows"))
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod native {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path};
    type Handle = *mut c_void;
    type Open = unsafe extern "C" fn(*const i8, u32, i16, u64) -> Handle;
    type Close = unsafe extern "C" fn(Handle) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
        fn FreeLibrary(module: Handle) -> i32;
    }

    struct Module(Handle);
    impl Drop for Module {
        fn drop(&mut self) { unsafe { FreeLibrary(self.0); } }
    }

    pub fn smoke_test(path: &Path) -> Result<(), (Option<i32>, String)> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            // Search only the DLL directory and System32 for dependencies.
            let module = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800);
            if module.is_null() {
                let err = std::io::Error::last_os_error();
                return Err((err.raw_os_error(), format!("LoadLibraryExW: {err}")));
            }
            let module = Module(module);
            let open = GetProcAddress(module.0, b"WinDivertOpen\0".as_ptr());
            let close = GetProcAddress(module.0, b"WinDivertClose\0".as_ptr());
            if open.is_null() || close.is_null() {
                return Err((None, "WinDivert API не найден в DLL.".into()));
            }
            let open: Open = std::mem::transmute(open);
            let close: Close = std::mem::transmute(close);
            // NETWORK=0, priority=0, SNIFF|RECV_ONLY=0x5, filter matches nothing.
            let handle = open(b"false\0".as_ptr().cast(), 0, 0, 0x5);
            if handle.is_null() || handle as isize == -1 {
                let err = std::io::Error::last_os_error();
                return Err((err.raw_os_error(), format!("WinDivertOpen: {err}")));
            }
            if close(handle) == 0 {
                let err = std::io::Error::last_os_error();
                return Err((err.raw_os_error(), format!("WinDivertClose: {err}")));
            }
            Ok(())
        }
    }
}

pub(crate) fn probe() -> Result<DpiProbeStatus, String> {
    let root = runtime_directory()?;
    let (dll, driver) = components(&root);
    let mut result = DpiProbeStatus {
        platform: std::env::consts::OS.into(),
        status: "unsupported".into(),
        windivert_dll_found: dll,
        windivert_driver_found: driver,
        driver_opened: false,
        resource_directory: root.display().to_string(),
        win32_error: None,
        message: "Требуется Windows x64.".into(),
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        if !dll || !driver {
            result.status = "dependencies_missing".into();
            result.message = "Распакуй весь архив TGU Desktop DPI Lab, включая dpi/windows.".into();
        } else {
            match native::smoke_test(&root.join("WinDivert.dll")) {
                Ok(()) => {
                    result.status = "driver_ok".into();
                    result.driver_opened = true;
                    result.message = "WinDivert открыт и закрыт успешно. Трафик не перехватывался и не изменялся.".into();
                }
                Err((code, message)) => {
                    result.win32_error = code;
                    result.status = if code == Some(5) { "admin_required" } else { "driver_error" }.into();
                    result.message = if code == Some(5) {
                        format!("{message}. Для лабораторной проверки запусти TGU от имени администратора.")
                    } else { message };
                }
            }
        }
    }
    Ok(result)
}

#[tauri::command]
pub async fn dpi_probe(app: AppHandle) -> Result<DpiProbeStatus, String> {
    // UI gating is not sufficient. Confirm the current RNMD ID against the server.
    let account = crate::rnmd_id::rnmd_status(app).await?;
    if !account.is_some_and(|a| a.has_tgu_plus) {
        return Err("Для DPI Lab требуется активная лицензия TGU+.".into());
    }
    tokio::task::spawn_blocking(probe).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_components_are_not_ready() {
        let root = std::env::temp_dir().join(format!("tgu-dpi-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(components(&root), (false, false));
        std::fs::write(root.join("WinDivert.dll"), []).unwrap();
        assert_eq!(components(&root), (true, false));
        let _ = std::fs::remove_dir_all(&root);
    }
}
