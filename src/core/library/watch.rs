use super::{LibraryEntry, classify_entry, real_directory, regular_file};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_secs(3);
const SETTLE: Duration = Duration::from_millis(650);

pub struct Watcher {
    pub changes: Receiver<()>,
    stop: Sender<()>,
}

impl Watcher {
    pub fn spawn(roots: Vec<PathBuf>) -> std::io::Result<Self> {
        let (stop, cancelled) = bounded(1);
        let (changed, changes) = bounded(1);
        std::thread::Builder::new()
            .name("library-watch".into())
            .spawn(move || {
                let mut last = fingerprint(&roots, &|| !cancelled.is_empty());
                let mut debounce = Debounce::default();
                while matches!(
                    cancelled.recv_timeout(if debounce.deadline.is_some() {
                        SETTLE
                    } else {
                        POLL
                    }),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout)
                ) {
                    let current = fingerprint(&roots, &|| !cancelled.is_empty());
                    if debounce.update(Instant::now(), current != last) {
                        let _ = changed.try_send(());
                    }
                    last = current;
                }
            })?;
        Ok(Self { changes, stop })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
    }
}

#[derive(Default)]
struct Debounce {
    deadline: Option<Instant>,
}

impl Debounce {
    fn update(&mut self, now: Instant, changed: bool) -> bool {
        if changed {
            self.deadline = Some(now + SETTLE);
        } else if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.deadline = None;
            return true;
        }
        false
    }
}

fn stamp(path: &Path) -> u64 {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    if let Ok(meta) = path.symlink_metadata() {
        meta.len().hash(&mut hash);
        meta.modified().ok().hash(&mut hash);
    }
    hash.finish()
}

fn fingerprint(roots: &[PathBuf], cancelled: &impl Fn() -> bool) -> u64 {
    let mut stack = roots.to_vec();
    let mut digest = 0u64;
    while let Some(path) = stack.pop() {
        if cancelled() {
            break;
        }
        if regular_file(&path) {
            digest = digest.wrapping_add(stamp(&path));
        } else if real_directory(&path)
            && let Ok(entries) = path.read_dir()
        {
            digest = digest.wrapping_add(stamp(&path));
            for entry in entries {
                if cancelled() {
                    return digest;
                }
                match entry.and_then(classify_entry) {
                    Ok(LibraryEntry::Directory(path)) => stack.push(path),
                    Ok(LibraryEntry::Audio(path) | LibraryEntry::Playlist(path)) => {
                        digest = digest.wrapping_add(stamp(&path));
                    }
                    _ => {}
                }
            }
        }
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_tracks_content_and_removed_files() {
        let fixture = super::super::tests::TestLibrary::new();
        let roots = [fixture.0.clone()];
        let empty = fingerprint(&roots, &|| false);
        let file = fixture.file("sample.mp3", b"sample");
        let initial = fingerprint(&roots, &|| false);
        assert_ne!(empty, initial);
        std::fs::write(&file, b"longer sample").unwrap();
        let changed = fingerprint(&roots, &|| false);
        assert_ne!(initial, changed);
        std::fs::remove_file(file).unwrap();
        assert_ne!(fingerprint(&roots, &|| false), changed);
    }

    #[test]
    fn bursts_trigger_one_scan_after_the_last_change() {
        let now = Instant::now();
        let mut state = Debounce::default();
        assert!(!state.update(now, true));
        assert!(!state.update(now + SETTLE, true));
        assert!(!state.update(now + SETTLE + Duration::from_millis(1), false));
        assert!(state.update(now + SETTLE * 2, false));
        assert!(!state.update(now + SETTLE * 3, false));
    }
}
