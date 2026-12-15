use super::youtube::{CancelOnDrop, DownloadQueue, DownloadedFile};
use crate::core::types::YtTrackItem;
use crate::core::ytm::session::Session;
use crossbeam_channel::{Receiver, unbounded};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Progress {
    pub downloaded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub total: usize,
}

impl Progress {
    pub fn label(self) -> String {
        format!(
            "Скачано {} · пропущено {} · ошибок {} · всего {}",
            self.downloaded, self.skipped, self.failed, self.total
        )
    }
}

pub enum Event {
    DestinationReady(PathBuf),
    Failed(String),
    Item(Progress, Option<PathBuf>),
    Done(Progress, bool, Option<String>),
}

pub struct Batch {
    cancel: CancelOnDrop,
    pub events: Receiver<Event>,
    pub progress: Progress,
}

impl Batch {
    pub fn spawn(
        items: Vec<YtTrackItem>,
        folder: PathBuf,
        session: Session,
    ) -> std::io::Result<Self> {
        let cancel = CancelOnDrop::default();
        let flag = cancel.flag();
        let (sender, events) = unbounded();
        let progress = Progress {
            total: items.len(),
            ..Progress::default()
        };
        std::thread::Builder::new()
            .name("playlist-download".into())
            .spawn(move || {
                let cancelled = || flag.load(Ordering::Acquire) || !session.active();
                let mut queue = DownloadQueue::new(folder.clone());
                if !cancelled() {
                    if let Err(message) = queue.prepare() {
                        let _ = sender
                            .send(Event::Failed(format!("{message} · Shift+D сменить папку")));
                        return;
                    }
                    if !cancelled() && sender.send(Event::DestinationReady(folder)).is_err() {
                        return;
                    }
                }
                run(
                    items,
                    &cancelled,
                    |item| queue.download(item, &session, &cancelled),
                    |event| sender.send(event).is_ok(),
                );
            })?;
        Ok(Self {
            cancel,
            events,
            progress,
        })
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
    pub fn cancelling(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

fn run(
    items: Vec<YtTrackItem>,
    cancelled: &impl Fn() -> bool,
    mut download: impl FnMut(&YtTrackItem) -> Result<DownloadedFile, String>,
    mut emit: impl FnMut(Event) -> bool,
) {
    let mut progress = Progress {
        total: items.len(),
        ..Progress::default()
    };
    let mut first_error = None;
    let mut indexed = std::collections::HashSet::new();
    for item in &items {
        if cancelled() {
            break;
        }
        let path = match download(item) {
            Ok(file) => {
                if file.already_present {
                    progress.skipped += 1;
                } else {
                    progress.downloaded += 1;
                }
                indexed.insert(file.path.clone()).then_some(file.path)
            }
            Err(_) if cancelled() => break,
            Err(error) => {
                progress.failed += 1;
                first_error.get_or_insert_with(|| crate::core::diagnostics::redact(&error));
                None
            }
        };
        if !emit(Event::Item(progress, path)) {
            return;
        }
    }
    emit(Event::Done(progress, cancelled(), first_error));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn item() -> YtTrackItem {
        YtTrackItem {
            id: "ExampleId01".into(),
            title: "Test".into(),
            artist: "Author".into(),
            webpage_url: String::new(),
            duration_ms: None,
            thumbnail: None,
        }
    }

    #[test]
    fn large_batch_counts_failures_existing_files_and_completed_downloads() {
        let mut index = 0;
        run(
            vec![item(); 1157],
            &|| false,
            |_| {
                index += 1;
                match index % 3 {
                    0 => Err("fixture error".into()),
                    remainder => Ok(DownloadedFile {
                        path: "track.opus".into(),
                        already_present: remainder == 1,
                        cover_missing: false,
                    }),
                }
            },
            |event| {
                if let Event::Done(stats, cancelled, error) = event {
                    assert!(!cancelled);
                    assert_eq!(error.as_deref(), Some("fixture error"));
                    assert_eq!(
                        stats,
                        Progress {
                            downloaded: 386,
                            skipped: 386,
                            failed: 385,
                            total: 1157
                        }
                    );
                }
                true
            },
        );
        assert_eq!(index, 1157);
    }

    #[test]
    fn cancellation_stops_before_the_next_item_and_does_not_count_interruption_as_failure() {
        let cancelled = Cell::new(false);
        let mut calls = 0;
        run(
            vec![item(); 2],
            &|| cancelled.get(),
            |_| {
                calls += 1;
                cancelled.set(true);
                Err("cancelled".into())
            },
            |event| {
                assert!(matches!(
                    event,
                    Event::Done(
                        Progress {
                            failed: 0,
                            total: 2,
                            ..
                        },
                        true,
                        None
                    )
                ));
                true
            },
        );
        assert_eq!(calls, 1);
    }
}
