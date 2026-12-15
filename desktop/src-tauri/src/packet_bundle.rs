//! Per-user data bundle. Only the build's pinned catalog is trusted, never a local command.
use std::{collections::BTreeMap, fs, io::Read, path::{Path, PathBuf}};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

const REV: &str = "7c8937de28e0cf6534e565f2ee3820450018e7f0";
const PIN: Option<&str> = option_env!("TGU_PACKET_CATALOG_SHA256");
const REPAIR: &str = "Повтори установку TGU с компонентом Flowseal.";
pub const LABELS: [&str; 15] = ["General","ALT","ALT2","ALT3","ALT4","ALT5","ALT6","ALT7","ALT8","ALT9","ALT10","ALT11","ALT12","ALT13","ALT14"];
pub const IDS: [&str; 15] = ["flowseal-0","flowseal-1","flowseal-2","flowseal-3","flowseal-4","flowseal-5","flowseal-6","flowseal-7","flowseal-8","flowseal-9","flowseal-10","flowseal-11","flowseal-12","flowseal-13","flowseal-14"];

pub fn directory(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?.join("dpi").join("flowseal-2.0.0");
    (PIN.is_some() && dir.exists()).then_some(dir)
}

#[derive(serde::Deserialize)]
pub struct Catalog {
    revision: String,
    files: BTreeMap<String,String>,
    profiles: BTreeMap<String,Vec<String>>,
}

fn checked(root: &Path, rel: &str, digest: &str, limit: u64) -> Result<Vec<u8>,String> {
    if !rel.split('/').all(|part| !matches!(part,""|"."|"..") &&
        part.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))) {
        return Err("Недопустимый путь компонента.".into());
    }
    let file = fs::File::open(root.join(rel)).map_err(|_|format!("Не найден {rel}. {REPAIR}"))?;
    let mut bytes = Vec::new();
    file.take(limit+1).read_to_end(&mut bytes).map_err(|_|format!("Ошибка чтения {rel}."))?;
    if bytes.len() as u64 > limit || format!("{:x}",Sha256::digest(&bytes)) != digest {
        return Err(format!("Не совпадает SHA-256 файла {rel}. {REPAIR}"));
    }
    Ok(bytes)
}

impl Catalog {
    fn open(root: &Path) -> Result<Self,String> {
        let bytes = checked(root, "catalog.json", PIN.ok_or(REPAIR)?, 512*1024)?;
        let catalog: Self = serde_json::from_slice(&bytes).map_err(|_|REPAIR.to_owned())?;
        if catalog.revision != REV || !IDS.iter().all(|id| catalog.profiles.contains_key(*id))
            || !["bin/winws2.exe","bin/WinDivert.dll","bin/WinDivert64.sys","bin/cygwin1.dll"]
                .iter().all(|name| catalog.files.contains_key(*name)) {
            return Err(REPAIR.into());
        }
        Ok(catalog)
    }
    pub fn present(root: &Path) -> bool {
        Self::open(root).is_ok_and(|c| c.files.keys().all(|p| root.join(p).is_file()))
    }
    pub fn stage(root: &Path, work: &Path, id: &str) -> Result<Option<Vec<String>>,String> {
        let mut catalog = Self::open(root)?;
        for (rel, digest) in catalog.files {
            let bytes = checked(root,&rel,&digest,16*1024*1024)?;
            let target = work.join(&rel);
            fs::create_dir_all(target.parent().ok_or(REPAIR)?).map_err(|e|e.to_string())?;
            fs::write(target,bytes).map_err(|e|e.to_string())?;
        }
        Ok(catalog.profiles.remove(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_tampering_oversize_and_path_escape() {
        let dir = std::env::temp_dir().join(format!("tgu-hash-{:016x}",rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let data = b"original";
        let digest = format!("{:x}",Sha256::digest(data));
        fs::write(dir.join("test"), data).unwrap();
        assert_eq!(checked(&dir,"test",&digest,8).unwrap(),data);
        assert!(checked(&dir,"test",&digest,7).is_err());
        assert!(checked(&dir,"../test",&digest,12).is_err());
        fs::write(dir.join("test"), b"modified").unwrap();
        assert!(checked(&dir,"test",&digest,8).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn prepared_catalog_matches_real_binaries_and_all_profiles() {
        let Some(source) = std::env::var_os("TGU_CI_PACKET_FIXTURE") else { return; };
        let source = PathBuf::from(source);
        assert!(Catalog::present(&source));
        let work = std::env::temp_dir().join(format!("tgu-packet-test-{:016x}",rand::random::<u64>()));
        fs::create_dir(&work).unwrap();
        let params=Catalog::stage(&source,&work,IDS[0]).unwrap().unwrap();
        assert!(params.iter().all(|p| p.starts_with("--")));
        let catalog = Catalog::open(&source).unwrap();
        assert_eq!(catalog.profiles.len(),15);
        for id in IDS { assert!(catalog.profiles[id].len()>10); }
        assert!(work.join("bin/winws2.exe").is_file());
        assert!(!work.join("service.bat").exists());
        fs::remove_dir_all(work).unwrap();
    }
}
