use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
pub struct StoredVkSession {
    pub token: String,
    #[serde(default)]
    pub uid: i64,
    #[serde(default)]
    pub display_name: String,
}

impl std::fmt::Debug for StoredVkSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StoredVkSession")
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

pub struct VkSecretStore(PathBuf);

impl VkSecretStore {
    pub fn new(directory: &Path) -> Self {
        Self(directory.join("vk-session"))
    }

    pub fn load(&self) -> io::Result<Option<StoredVkSession>> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            match fs::symlink_metadata(&self.0) {
                Ok(metadata)
                    if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 =>
                {
                    return Err(io::Error::other(
                        "Небезопасные права файла сессии VK Музыки",
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        let bytes = match fs::read(&self.0) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        #[cfg(windows)]
        let bytes = dpapi(&bytes, false)?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| io::Error::other("Повреждён файл сессии VK Музыки"))
    }

    pub fn save(&self, session: &StoredVkSession) -> io::Result<()> {
        let bytes = serde_json::to_vec(session)
            .map_err(|_| io::Error::other("Сохранение сессии VK Музыки"))?;
        #[cfg(windows)]
        return crate::config::atomic_write(&self.0, &dpapi(&bytes, true)?);
        #[cfg(not(windows))]
        crate::config::atomic_write(&self.0, &bytes)
    }

    pub fn clear(&self) -> io::Result<()> {
        match fs::remove_file(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[cfg(windows)]
fn dpapi(input: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().map_err(io::Error::other)?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe { LocalFree(output.pbData.cast()) };
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vk_secret_store_round_trip_and_clear() {
        let dir =
            std::env::temp_dir().join(format!("term-player-vk-secret-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = VkSecretStore::new(&dir);
        assert!(store.load().unwrap().is_none());
        store
            .save(&StoredVkSession {
                token: "vk1.a.test_token".into(),
                uid: 12345,
                display_name: "Test User".into(),
            })
            .unwrap();
        let loaded = store.load().unwrap().expect("session saved");
        assert_eq!(loaded.token, "vk1.a.test_token");
        assert_eq!(loaded.uid, 12345);
        assert_eq!(loaded.display_name, "Test User");
        store.clear().unwrap();
        assert!(store.load().unwrap().is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
