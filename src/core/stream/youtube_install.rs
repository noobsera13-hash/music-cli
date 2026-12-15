use super::youtube::YT_DLP_BIN_NAME;
use crate::config::{app_data_dir, atomic_write_with_mode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
const DOWNLOADS: &str = "https://github.com/yt-dlp/yt-dlp/releases/download";
const CHECKSUMS: &str = "SHA2-256SUMS";

#[cfg(all(windows, not(target_arch = "x86")))]
const ASSET: &str = "yt-dlp.exe";
#[cfg(all(windows, target_arch = "x86"))]
const ASSET: &str = "yt-dlp_x86.exe";
#[cfg(target_os = "macos")]
const ASSET: &str = "yt-dlp_macos";
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const ASSET: &str = "yt-dlp_linux_aarch64";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const ASSET: &str = "yt-dlp_linux";
#[cfg(not(any(
    windows,
    target_os = "macos",
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
const ASSET: &str = "yt-dlp";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum InstallError {
    Release,
    Checksums,
    Download,
    Mismatch,
    Write,
}

impl InstallError {
    pub(super) fn message(&self) -> &'static str {
        match self {
            Self::Release => "Не удалось получить релиз yt-dlp. Проверь доступ к GitHub",
            Self::Checksums => {
                "Нет контрольной суммы SHA-256 для yt-dlp. Повтори попытку или установи yt-dlp из пакетного менеджера"
            }
            Self::Download => "Не удалось скачать yt-dlp. Проверь доступ к GitHub",
            Self::Mismatch => {
                "SHA-256 скачанного yt-dlp не совпала. Повтори попытку или установи yt-dlp из пакетного менеджера"
            }
            Self::Write => "Не удалось сохранить проверенный yt-dlp. Проверь права папки настроек",
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

pub(super) fn managed_path() -> PathBuf {
    app_data_dir().join("bin").join(YT_DLP_BIN_NAME)
}

pub(super) fn install() -> Result<(), InstallError> {
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(90)))
        .user_agent(concat!("music-cli/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    install_verified(ASSET, &managed_path(), |url, limit| {
        let response = agent.get(url).call().ok()?;
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= limit).then_some(bytes)
    })
}

fn install_verified(
    asset: &str,
    target: &Path,
    mut fetch: impl FnMut(&str, u64) -> Option<Vec<u8>>,
) -> Result<(), InstallError> {
    let metadata = fetch(LATEST, 2 * 1024 * 1024).ok_or(InstallError::Release)?;
    let release: Release = serde_json::from_slice(&metadata).map_err(|_| InstallError::Release)?;
    let tag = release.tag_name;
    if tag.split('.').count() != 3
        || !tag
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err(InstallError::Release);
    }
    // Both assets must come from the same release even if “latest” changes mid-download.
    let manifest = fetch(&format!("{DOWNLOADS}/{tag}/{CHECKSUMS}"), 64 * 1024)
        .ok_or(InstallError::Checksums)?;
    let expected = asset_checksum(&manifest, asset)?;
    let bytes = fetch(&format!("{DOWNLOADS}/{tag}/{asset}"), 128 * 1024 * 1024)
        .ok_or(InstallError::Download)?;
    if !expected.eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(&bytes))) {
        return Err(InstallError::Mismatch);
    }
    atomic_write_with_mode(target, &bytes, 0o700).map_err(|_| InstallError::Write)
}

fn asset_checksum<'a>(manifest: &'a [u8], asset: &str) -> Result<&'a str, InstallError> {
    let text = std::str::from_utf8(manifest).map_err(|_| InstallError::Checksums)?;
    let mut matched = text.lines().filter_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        let name = name.trim_start();
        (name.strip_prefix('*').unwrap_or(name) == asset).then_some(hash)
    });
    match (matched.next(), matched.next()) {
        (Some(hash), None) if hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()) => {
            Ok(hash)
        }
        _ => Err(InstallError::Checksums),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ytm::secrets::PrivateDir;
    use std::fs;

    #[test]
    fn writes_only_the_verified_asset_from_the_same_release() {
        let dir = PrivateDir::temporary().unwrap();
        let target = dir.path();
        fs::write(&target, b"existing").unwrap();
        let release = "2026.11.23";
        let asset = "yt-dlp_macos";
        let checksum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let manifest_url = format!("{DOWNLOADS}/{release}/{CHECKSUMS}");
        let binary_url = format!("{DOWNLOADS}/{release}/{asset}");
        for (body, expected) in [(b"bad", Err(InstallError::Mismatch)), (b"abc", Ok(()))] {
            let mut urls = Vec::new();
            let result = install_verified(asset, &target, |url, _| {
                urls.push(url.to_owned());
                if url == LATEST {
                    Some(format!(r#"{{"tag_name":"{release}"}}"#).into_bytes())
                } else if url == manifest_url {
                    Some(format!("{checksum} *{asset}\r\n").into_bytes())
                } else if url == binary_url {
                    Some(body.to_vec())
                } else {
                    None
                }
            });
            assert_eq!(result, expected);
            assert_eq!(urls, [LATEST, &manifest_url, &binary_url]);
            assert_eq!(
                fs::read(&target).unwrap(),
                if result.is_ok() {
                    b"abc".as_slice()
                } else {
                    b"existing"
                }
            );
            assert_eq!(target.parent().unwrap().read_dir().unwrap().count(), 1);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(target).unwrap().permissions().mode() & 0o700,
                0o700
            );
        }
    }

    #[test]
    fn refuses_missing_ambiguous_or_malformed_checksums_before_requesting_the_binary() {
        let dir = PrivateDir::temporary().unwrap();
        let hash = "a".repeat(64);
        for manifest in [
            format!("{}  yt-dlp.exe.old\n", hash),
            format!("{hash}  yt-dlp.exe\n{hash} *yt-dlp.exe\n"),
            "invalid  yt-dlp.exe\n".into(),
        ] {
            assert_eq!(
                install_verified("yt-dlp.exe", &dir.path(), |url, _| {
                    if url == LATEST {
                        Some(br#"{"tag_name":"2026.11.23"}"#.to_vec())
                    } else {
                        assert!(url.ends_with(CHECKSUMS));
                        Some(manifest.as_bytes().to_vec())
                    }
                }),
                Err(InstallError::Checksums)
            );
            assert!(!dir.path().exists());
        }
    }
}
