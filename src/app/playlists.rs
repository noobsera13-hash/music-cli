use super::App;
use crate::core::library::imported::{ImportJob, Outcome, Resolution, Store};
use crate::core::library::{imported, regular_file, stable_track_id};
use crate::core::queue::{QueueSource, ytm_track_id};
use crate::core::ytm::model::valid_video_id;
use crate::ui::text_input::TextField;
use crossbeam_channel::TryRecvError;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Browse,
    Input,
    Progress,
    DownloadFolder(usize),
    SaveRemote,
    Details(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntryFilter {
    #[default]
    All,
    Local,
    YouTube,
    Remote,
    Missed,
}

impl EntryFilter {
    pub fn next(self, has_remote: bool) -> Self {
        match self {
            Self::All => Self::Local,
            Self::Local => Self::YouTube,
            Self::YouTube if has_remote => Self::Remote,
            Self::YouTube | Self::Remote => Self::Missed,
            Self::Missed => Self::All,
        }
    }

    fn matches(self, resolution: &Resolution) -> bool {
        matches!(
            (self, resolution),
            (Self::All, _)
                | (Self::Local, Resolution::Local(_))
                | (Self::YouTube, Resolution::YouTube(_))
                | (
                    Self::Remote,
                    Resolution::Yandex(_)
                        | Resolution::SoundCloud(_)
                        | Resolution::Spotify(_)
                        | Resolution::Vk(_)
                )
                | (Self::Missed, Resolution::Missed(_))
        )
    }
}

#[derive(Default)]
pub struct PlaylistState {
    path: Option<PathBuf>,
    pub store: Store,
    pub screen: Option<Screen>,
    pub input: TextField,
    pub job: Option<ImportJob>,
    pub cancelling: bool,
    pub batch: Option<crate::core::stream::batch::Batch>,
    pub selection: usize,
    pub filter: EntryFilter,
    pub counts: imported::Counts,
    pub visible_entries: Vec<usize>,
    /// Position in `visible_entries`, which maps each displayed row to the stored playlist.
    pub entry: usize,
    pub message: Option<String>,
    pending_remote: Option<imported::ImportedEntry>,
}

impl PlaylistState {
    pub(super) fn load(path: PathBuf) -> Self {
        let (store, message) = match Store::load(&path) {
            Ok(store) => (store, None),
            Err(error) => (
                Store::default(),
                Some(format!(
                    "Не удалось открыть сохранённые плейлисты · {}",
                    crate::core::diagnostics::redact(&error.to_string())
                )),
            ),
        };
        Self {
            path: Some(path),
            store,
            message,
            ..Self::default()
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let (selected, len) = match self.screen {
            Some(Screen::Browse) => (&mut self.selection, self.store.playlists.len()),
            Some(Screen::Details(_)) => {
                self.message = None;
                (&mut self.entry, self.visible_entries.len())
            }
            _ => return,
        };
        *selected = selected
            .saturating_add_signed(delta)
            .min(len.saturating_sub(1));
    }

    pub fn set_filter(&mut self, filter: EntryFilter) {
        let Some(Screen::Details(index)) = self.screen else {
            return;
        };
        self.filter = filter;
        self.entry = 0;
        self.message = None;
        self.visible_entries.clear();
        self.visible_entries.extend(
            self.store.playlists[index]
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| filter.matches(&entry.resolution))
                .map(|(index, _)| index),
        );
    }

    pub fn selected_entry(&self) -> Option<usize> {
        self.visible_entries.get(self.entry).copied()
    }

    fn open_details(&mut self) {
        let Some(playlist) = self.store.playlists.get(self.selection) else {
            self.screen = Some(Screen::Browse);
            return;
        };
        self.counts = playlist.counts();
        self.screen = Some(Screen::Details(self.selection));
        self.set_filter(EntryFilter::All);
    }
}

impl App {
    pub fn toggle_playlists(&mut self) {
        let state = &mut self.playlists;
        state.screen = if state.screen.is_some() {
            None
        } else if state.job.is_some() {
            Some(Screen::Progress)
        } else {
            Some(Screen::Browse)
        };
        self.search_focused = false;
        self.hitboxes.invalidate();
    }

    pub fn begin_playlist_import(&mut self) {
        self.playlists.message = None;
        self.playlists.input.clear();
        self.playlists.screen = if self.playlists.job.is_some() {
            Some(Screen::Progress)
        } else {
            Some(Screen::Input)
        };
    }

    pub fn submit_playlist_import(&mut self) {
        let state = &mut self.playlists;
        let input = state.input.path_on_submit();
        if input.is_empty() || input.len() > 8192 {
            state.message = Some("Вставь ссылку или путь к файлу (до 8192 байт)".into());
            return;
        }
        let Some(path) = state.path.clone() else {
            state.message = Some("Папка для сохранения плейлистов недоступна".into());
            return;
        };
        let local = self.tracks_by_id.values().cloned().collect();
        match imported::spawn(input.to_owned(), local, path) {
            Ok(job) => {
                state.job = Some(job);
                state.cancelling = false;
                state.message = None;
                state.screen = Some(Screen::Progress);
            }
            Err(_) => state.message = Some("Не удалось запустить импорт".into()),
        }
    }

    pub fn cancel_or_back_playlists(&mut self) {
        let state = &mut self.playlists;
        match state.screen {
            Some(Screen::SaveRemote) => {
                state.pending_remote = None;
                state.screen = None;
            }
            Some(Screen::DownloadFolder(index)) => {
                state.screen = Some(Screen::Details(index));
                state.message = None;
            }
            Some(Screen::Input | Screen::Details(_)) => {
                state.screen = Some(Screen::Browse);
                state.message = None;
            }
            Some(Screen::Progress) => {
                if let Some(job) = &state.job {
                    job.cancel();
                    state.cancelling = true;
                }
            }
            _ => self.toggle_playlists(),
        }
    }

    pub fn open_selected_playlist(&mut self) {
        self.playlists.open_details();
        self.hitboxes.invalidate();
    }

    pub(super) fn poll_playlist_import(&mut self) {
        let state = &mut self.playlists;
        let Some(job) = &state.job else { return };
        let outcome = match job.result.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Outcome::Failed("Импорт прервался".into()),
        };
        self.finish_playlist_import(outcome);
    }

    fn finish_playlist_import(&mut self, outcome: Outcome) {
        let state = &mut self.playlists;
        // The import can finish after F7 was hidden and F9 opened a new draft.
        let showing_progress = state.screen == Some(Screen::Progress);
        state.job = None;
        state.cancelling = false;
        self.hitboxes.invalidate();
        match outcome {
            Outcome::Saved(store) => {
                let index = store.playlists.len().saturating_sub(1);
                let name = store.playlists.last().map(|p| p.name.clone());
                state.store = state
                    .path
                    .as_deref()
                    .and_then(|path| Store::load(path).ok())
                    .unwrap_or(store);
                state.selection = index.min(state.store.playlists.len().saturating_sub(1));
                if !state
                    .store
                    .playlists
                    .get(index)
                    .is_some_and(|p| Some(&p.name) == name.as_ref())
                {
                    if showing_progress {
                        state.screen = Some(Screen::Browse);
                    }
                    self.set_status("Список плейлистов изменился · F7 открыть");
                    return;
                }
                if showing_progress {
                    state.open_details();
                }
                self.set_status("Плейлист сохранён · F7 открыть");
            }
            Outcome::Cancelled => {
                if showing_progress {
                    state.screen = Some(Screen::Browse);
                }
                self.set_status("Импорт отменён");
            }
            Outcome::Failed(message) => {
                if showing_progress {
                    state.screen = Some(Screen::Input);
                    state.message = Some(message.clone());
                }
                self.set_status(message);
            }
        }
    }

    fn selected_remote(&self) -> Option<imported::ImportedEntry> {
        use crate::core::types::SourceTab;
        let (original, resolution) = match self.active_tab {
            SourceTab::YouTube => {
                let crate::core::ytm::model::YtmItem::Track { item, .. } = self.ytm.selected()?
                else {
                    return None;
                };
                let item = item.clone();
                (
                    imported::OriginalTrack {
                        title: item.title.clone(),
                        artist: item.artist.clone(),
                        duration_ms: item.duration_ms,
                        ..Default::default()
                    },
                    Resolution::YouTube(item),
                )
            }
            SourceTab::Yandex => {
                let item = self.ym.current_tracks()?.get(self.ym.selected)?.clone();
                if item.kind.as_deref() == Some("album") {
                    return None;
                }
                (
                    imported::OriginalTrack {
                        title: item.title.clone(),
                        artist: item.artist.clone(),
                        album: item.album.clone(),
                        duration_ms: item.duration_ms,
                        path: None,
                    },
                    Resolution::Yandex(item),
                )
            }
            SourceTab::SoundCloud => {
                let item = self.sc.current_tracks()?.get(self.sc.selected)?.clone();
                (
                    imported::OriginalTrack {
                        title: item.title.clone(),
                        artist: item.artist.clone(),
                        duration_ms: item.duration_ms,
                        ..Default::default()
                    },
                    Resolution::SoundCloud(item),
                )
            }
            SourceTab::Spotify => {
                let item = self.spotify.selected_track()?.clone();
                (
                    imported::OriginalTrack {
                        title: item.title.clone(),
                        artist: item.artist.clone(),
                        album: item.album.clone(),
                        duration_ms: (item.duration_ms > 0).then_some(item.duration_ms),
                        ..Default::default()
                    },
                    Resolution::Spotify(item),
                )
            }
            SourceTab::Vk => {
                let item = self.vk.selected_track()?.clone();
                (
                    imported::OriginalTrack {
                        title: item.title.clone(),
                        artist: item.artist.clone(),
                        duration_ms: item.duration_ms,
                        ..Default::default()
                    },
                    Resolution::Vk(item),
                )
            }
            _ => return None,
        };
        Some(imported::ImportedEntry {
            original,
            resolution,
        })
    }

    pub fn add_remote_track(&mut self, to_queue: bool) {
        let Some(entry) = self.selected_remote() else {
            self.set_status("Выбери трек YouTube Music, Яндекс Музыки, SoundCloud, Spotify или VK");
            return;
        };
        if to_queue {
            let Some(entry) = remote_queue_entry(&entry.resolution) else {
                return;
            };
            if self.queue.current().is_none() {
                self.start_queue(vec![entry], 0, true, None, false);
            } else {
                self.queue.append(vec![entry]);
                self.prime_next_track();
            }
            self.set_status("Трек добавлен в очередь");
            return;
        }
        self.playlists.pending_remote = Some(entry);
        self.playlists.input.clear();
        if let Some(playlist) = self.playlists.store.playlists.get(self.playlists.selection) {
            self.playlists.input.set(&playlist.name);
        }
        self.playlists.message = None;
        self.playlists.screen = Some(Screen::SaveRemote);
        self.hitboxes.invalidate();
    }

    pub fn save_remote_track(&mut self) {
        let name = self.playlists.input.as_str().trim();
        if name.is_empty() {
            self.playlists.message = Some("Введи название плейлиста".into());
            return;
        }
        let (Some(path), Some(entry)) = (&self.playlists.path, &self.playlists.pending_remote)
        else {
            return;
        };
        match Store::add_track(path, name, entry.clone()) {
            Ok(store) => {
                self.playlists.store = store;
                self.playlists.pending_remote = None;
                self.playlists.screen = None;
                self.set_status("Трек сохранён в плейлисте");
            }
            Err(error) => self.playlists.message = Some(format!("Плейлист не сохранён · {error}")),
        }
    }

    pub fn choose_playlist_download_folder(&mut self, force_picker: bool) {
        if let Some(batch) = &self.playlists.batch {
            batch.cancel();
            return;
        }
        let Some(Screen::Details(index)) = self.playlists.screen else {
            return;
        };
        if self.playlists.counts.youtube == 0 {
            self.playlists.message =
                Some("В плейлисте нет треков YouTube Music для загрузки".into());
            return;
        }
        if !force_picker && let Some(folder) = self.config.import_download_dir.clone() {
            self.start_playlist_download(index, folder);
            return;
        }
        self.playlists.input.clear();
        if let Some(folder) = &self.config.import_download_dir {
            self.playlists.input.set(&folder.to_string_lossy());
        }
        self.playlists.screen = Some(Screen::DownloadFolder(index));
        self.playlists.message = None;
    }

    pub fn submit_playlist_download_folder(&mut self) {
        let Some(Screen::DownloadFolder(index)) = self.playlists.screen else {
            return;
        };
        let input = self.playlists.input.path_on_submit();
        if input.trim().is_empty() {
            self.playlists.message = Some("Укажи папку для загрузок".into());
            return;
        }
        let folder = crate::config::expand_user_path(input);
        let Ok(folder) = std::path::absolute(folder) else {
            self.playlists.message = Some("Не удалось прочитать путь".into());
            return;
        };
        self.playlists.screen = Some(Screen::Details(index));
        self.start_playlist_download(index, folder);
    }

    fn start_playlist_download(&mut self, index: usize, folder: PathBuf) {
        let Some(playlist) = self.playlists.store.playlists.get(index) else {
            return;
        };
        let items: Vec<_> = playlist
            .entries
            .iter()
            .filter_map(|entry| match &entry.resolution {
                Resolution::YouTube(item) => Some(item.clone()),
                _ => None,
            })
            .collect();
        if items.is_empty() {
            self.playlists.message =
                Some("В плейлисте нет треков YouTube Music для загрузки".into());
            return;
        }
        match crate::core::stream::batch::Batch::spawn(
            items,
            folder,
            self.ytm.account.session.clone(),
        ) {
            Ok(batch) => {
                self.playlists.batch = Some(batch);
                self.playlists.message = None;
            }
            Err(error) => {
                self.playlists.message = Some(format!("Не удалось запустить загрузку · {error}"))
            }
        }
    }

    fn finish_playlist_download(&mut self, message: String) {
        self.playlists.batch = None;
        // A background download can finish while another dialog owns the input hint.
        if matches!(self.playlists.screen, Some(Screen::Details(_))) {
            self.playlists.message = Some(message.clone());
        }
        self.set_status(message);
    }

    pub(super) fn poll_playlist_download(&mut self) {
        use crate::core::stream::batch::Event;
        let mut index_changed = false;
        let until = std::time::Instant::now() + std::time::Duration::from_millis(6);
        while let Some(batch) = &self.playlists.batch {
            let event = match batch.events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => Event::Failed("Загрузка прервалась".into()),
            };
            match event {
                Event::DestinationReady(folder) => {
                    if self.config.import_download_dir.as_ref() != Some(&folder) {
                        self.config.import_download_dir = Some(folder);
                        self.persist_config();
                    }
                }
                Event::Failed(message) => self.finish_playlist_download(message),
                Event::Item(progress, path) => {
                    if let Some(batch) = &mut self.playlists.batch {
                        batch.progress = progress;
                    }
                    if let Some(path) = path {
                        index_changed |= self.index_download(&path);
                    }
                }
                Event::Done(progress, cancelled, error) => {
                    let message = if cancelled {
                        format!("Загрузка отменена · {}", progress.label())
                    } else if let Some(error) = error {
                        format!("{} · {error}", progress.label())
                    } else {
                        progress.label()
                    };
                    self.finish_playlist_download(message);
                }
            }
            if std::time::Instant::now() >= until {
                break;
            }
        }
        if index_changed {
            self.reindex_library();
        }
    }

    pub fn play_imported_playlist(&mut self, index: usize, first: Option<usize>) {
        let Some(playlist) = self.playlists.store.playlists.get(index) else {
            return;
        };
        let mut entries = Vec::new();
        let mut start = None;
        for (row, entry) in playlist.entries.iter().enumerate() {
            let item = match &entry.resolution {
                Resolution::Local(path) if path.is_absolute() && regular_file(path) => {
                    let id = stable_track_id(path);
                    self.local_track(id)
                        .cloned()
                        .or_else(|| imported::local_metadata(path))
                        .map(|meta| (meta.id, QueueSource::ImportedLocal(Arc::new(meta))))
                }
                source => remote_queue_entry(source),
            };
            if Some(row) == first && item.is_some() {
                start = Some(entries.len());
            }
            entries.extend(item);
        }
        if entries.is_empty() || (first.is_some() && start.is_none()) {
            self.playlists.message =
                Some("Нет доступного аудио для выбранной записи. F5 играет найденные треки".into());
            return;
        }
        let message = format!("Плейлист · {}", playlist.name);
        self.start_queue(entries, start.unwrap_or(0), true, None, false);
        self.playlists.screen = None;
        self.hitboxes.invalidate();
        self.set_status(message);
    }
}

fn remote_queue_entry(source: &Resolution) -> Option<(crate::core::types::TrackId, QueueSource)> {
    match source {
        Resolution::YouTube(item) if valid_video_id(&item.id) => {
            Some((ytm_track_id(&item.id), QueueSource::Ytm(item.clone())))
        }
        Resolution::Yandex(item) => Some((item.track_id(), QueueSource::Yandex(item.clone()))),
        Resolution::SoundCloud(item) => {
            Some((item.track_id(), QueueSource::SoundCloud(item.clone())))
        }
        Resolution::Spotify(item) => Some((item.track_id(), QueueSource::Spotify(item.clone()))),
        Resolution::Vk(item) => Some((item.track_id(), QueueSource::Vk(item.clone()))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::core::library::tests::TestLibrary;
    use crate::core::types::YtTrackItem;
    use std::time::{Duration, Instant};

    fn youtube_entry() -> imported::ImportedEntry {
        imported::ImportedEntry {
            original: Default::default(),
            resolution: Resolution::YouTube(YtTrackItem {
                id: "ExampleId01".into(),
                title: "Test".into(),
                artist: "Author".into(),
                webpage_url: String::new(),
                duration_ms: None,
                thumbnail: None,
            }),
        }
    }

    fn playlist_app() -> App {
        let (mut app, _, _) = App::for_test(AppConfig::default());
        app.playlists
            .store
            .playlists
            .push(imported::ImportedPlaylist {
                name: "Test".into(),
                note: None,
                entries: vec![youtube_entry()],
            });
        app.open_selected_playlist();
        app
    }

    fn drain_download(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.playlists.batch.is_some() {
            app.poll_playlist_download();
            assert!(Instant::now() < deadline, "download never finished");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn finishing_a_hidden_import_never_replaces_the_save_track_dialog() {
        let mut app = playlist_app();
        app.playlists.screen = Some(Screen::SaveRemote);
        app.playlists.input.set("Draft name");
        app.playlists.pending_remote = Some(youtube_entry());
        app.playlists.message = Some("Draft message".into());
        let store = std::mem::take(&mut app.playlists.store);
        for outcome in [
            Outcome::Saved(store),
            Outcome::Cancelled,
            Outcome::Failed("Import error".into()),
        ] {
            app.finish_playlist_import(outcome);
            assert!(app.playlists.screen == Some(Screen::SaveRemote));
            assert_eq!(app.playlists.input.as_str(), "Draft name");
            assert_eq!(app.playlists.message.as_deref(), Some("Draft message"));
            assert!(app.playlists.pending_remote.is_some());
        }
    }

    #[test]
    fn replacing_the_store_during_import_does_not_open_a_stale_row() {
        let fixture = TestLibrary::new();
        let mut app = playlist_app();
        app.playlists.path =
            Some(fixture.file("playlists.json", br#"{"version":1,"playlists":[]}"#));
        app.playlists.screen = Some(Screen::Progress);
        let store = std::mem::take(&mut app.playlists.store);
        app.finish_playlist_import(Outcome::Saved(store));
        assert!(app.playlists.screen == Some(Screen::Browse));
        assert!(app.playlists.store.playlists.is_empty());
        assert_eq!(app.playlists.selection, 0);
    }

    #[test]
    fn download_without_youtube_tracks_does_not_prompt_for_a_folder() {
        let mut app = playlist_app();
        app.playlists.store.playlists[0].entries[0].resolution =
            Resolution::Missed("unavailable".into());
        app.open_selected_playlist();
        app.choose_playlist_download_folder(false);
        assert!(app.playlists.screen == Some(Screen::Details(0)));
        assert!(
            app.playlists
                .message
                .as_deref()
                .unwrap()
                .contains("YouTube")
        );
        assert!(app.playlists.batch.is_none());
    }

    #[test]
    fn invalid_download_destination_keeps_the_previous_setting() {
        let fixture = TestLibrary::new();
        let file = fixture.file("not-a-folder.txt", b"unchanged");
        let mut app = playlist_app();
        app.config.import_download_dir = Some(fixture.0.clone());
        app.choose_playlist_download_folder(true);
        app.playlists.input.set(&file.to_string_lossy());
        app.submit_playlist_download_folder();
        drain_download(&mut app);
        assert_eq!(app.config.import_download_dir.as_ref(), Some(&fixture.0));
        assert_eq!(std::fs::read(&file).unwrap(), b"unchanged");
        assert!(
            app.playlists
                .message
                .as_deref()
                .unwrap()
                .contains("Shift+D")
        );
    }

    #[test]
    fn background_download_keeps_the_open_editor_message() {
        let fixture = TestLibrary::new();
        let file = fixture.file("Test [ExampleId01].mp3", b"existing");
        for folder in [fixture.0.clone(), file] {
            let mut app = playlist_app();
            app.start_playlist_download(0, folder);
            app.playlists.screen = Some(Screen::SaveRemote);
            app.playlists.message = Some("Введи название плейлиста".into());
            drain_download(&mut app);
            assert_eq!(
                app.playlists.message.as_deref(),
                Some("Введи название плейлиста")
            );
            assert!(app.status_msg.is_some());
        }
    }

    #[test]
    fn already_downloaded_playlist_tracks_are_indexed_without_redownloading() {
        let fixture = TestLibrary::new();
        let file = fixture.file("Test [ExampleId01].mp3", b"existing");
        let mut app = playlist_app();
        app.choose_playlist_download_folder(true);
        app.playlists
            .input
            .set(&format!("'{}'", fixture.0.display()));
        app.submit_playlist_download_folder();
        drain_download(&mut app);
        assert_eq!(app.config.import_download_dir.as_ref(), Some(&fixture.0));
        assert!(
            app.playlists
                .message
                .as_deref()
                .unwrap()
                .contains("пропущено 1")
        );
        assert_eq!(app.tracks_by_id.len(), 1);
        assert_eq!(std::fs::read(file).unwrap(), b"existing");
    }
}
