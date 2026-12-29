use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

static SERIAL: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub files: usize,
    pub bytes: u64,
}

pub fn temporary_path(dir: &Path) -> PathBuf {
    dir.join(format!(
        ".music-{}-{}.part",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ))
}

fn entries(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let Ok(files) = dir.read_dir() else {
        return Vec::new();
    };
    files
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            if !name.starts_with("sc-")
                || !matches!(
                    path.extension()?.to_str()?,
                    "mp3" | "aac" | "opus" | "ogg" | "m4a"
                )
            {
                return None;
            }
            let info = path.symlink_metadata().ok()?;
            info.is_file().then(|| {
                (
                    path,
                    info.len(),
                    info.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                )
            })
        })
        .collect()
}

pub fn stats(dir: &Path) -> Stats {
    let files = entries(dir);
    Stats {
        files: files.len(),
        bytes: files.iter().map(|(_, size, _)| size).sum(),
    }
}

fn evict(dir: &Path, path: &Path) -> io::Result<()> {
    let renamed = temporary_path(dir);
    fs::rename(path, &renamed)?;
    if let Err(error) = fs::remove_file(&renamed) {
        let _ = fs::rename(&renamed, path);
        return Err(error);
    }
    let _ = fs::remove_file(crate::core::art::cover_sidecar_path(path));
    Ok(())
}

pub fn clear(dir: &Path, keep: &[PathBuf]) -> (Stats, usize) {
    let mut failures = 0;
    for (path, _, _) in entries(dir) {
        if !keep.contains(&path) && evict(dir, &path).is_err() {
            failures += 1;
        }
    }
    (stats(dir), failures)
}

pub fn prune(dir: &Path, limit: u64, keep: &[PathBuf]) {
    let mut files = entries(dir);
    let mut bytes: u64 = files.iter().map(|(_, size, _)| *size).sum();
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, size, _) in files {
        if bytes <= limit {
            break;
        }
        if !keep.contains(&path) && evict(dir, &path).is_ok() {
            bytes -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_clear_and_limit_preserve_parts_and_in_use_streams() {
        let dir =
            crate::core::ytm::secrets::PrivateDir::in_directory(&std::env::temp_dir()).unwrap();
        let root = dir.directory();
        let active = root.join("sc-1.mp3");
        let extra = root.join("sc-2.mp3");
        let part = root.join("sc-2.part");
        let active_cover = crate::core::art::cover_sidecar_path(&active);
        let extra_cover = crate::core::art::cover_sidecar_path(&extra);
        for path in [&active, &extra, &part, &active_cover, &extra_cover] {
            fs::write(path, b"test").unwrap();
        }
        assert_eq!(stats(root), Stats { files: 2, bytes: 8 });
        prune(root, 4, std::slice::from_ref(&active));
        assert!(!extra.exists() && !extra_cover.exists());
        assert!(active_cover.exists());
        fs::write(&extra, b"test").unwrap();
        fs::write(&extra_cover, b"test").unwrap();
        assert_eq!(
            clear(root, std::slice::from_ref(&active)),
            (Stats { files: 1, bytes: 4 }, 0)
        );
        assert!(active.exists() && active_cover.exists() && part.exists());
        assert!(!extra.exists() && !extra_cover.exists());
    }
}
