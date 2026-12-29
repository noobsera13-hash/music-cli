use super::App;
use super::transport::OpenIntent;
use crate::core::queue::{QueueEntryId, QueueSource};
use crate::core::sc::api::ResolvedScAudio;
use crate::core::sc::model::{ScPlaylist, ScSection, ScTrackItem, ScUser};
use crate::core::sc::worker::{ScRequest, ScResponse};
use crate::core::types::{Playable, RequestId, SourceTab};
use crate::ui::text_input::TextField;

pub enum ScAuthDialog {
    TokenInput { input: TextField, status: String },
    AccountMenu,
}

#[derive(Default)]
pub struct ScState {
    pub section: ScSection,
    pub account: Option<ScUser>,
    pub auth_dialog: Option<ScAuthDialog>,
    pub search: TextField,
    pub search_tracks: Vec<ScTrackItem>,
    pub search_busy: bool,
    pub search_req: Option<RequestId>,

    pub discover_tracks: Vec<ScTrackItem>,
    pub discover_next: Option<String>,
    discover_loaded: bool,
    discover_req: Option<(RequestId, Option<String>)>,
    pub cache_stats: Option<crate::core::sc::cache::Stats>,
    pub likes_tracks: Vec<ScTrackItem>,
    pub likes_loaded: bool,
    pub likes_busy: bool,
    pub likes_req: Option<RequestId>,

    pub playlists: Vec<ScPlaylist>,
    pub playlists_loaded: bool,
    pub playlists_busy: bool,
    pub playlists_req: Option<RequestId>,

    pub open_playlist: Option<(String, String, Vec<ScTrackItem>)>,
    pub playlist_tracks_busy: bool,
    pub playlist_tracks_req: Option<RequestId>,

    pub selected: usize,
    pub scroll: usize,
    pub error: Option<String>,
    pub(super) pending_resolve:
        Option<(RequestId, QueueEntryId, u64, OpenIntent, std::time::Instant)>,
    pub(super) retried_entry: Option<QueueEntryId>,
    pub(super) skip_chain: usize,
    pub(super) session_loaded: bool,
}

impl ScState {
    pub fn is_busy(&self) -> bool {
        match self.section {
            ScSection::Search => self.search_busy,
            ScSection::Discover => self.discover_req.is_some() && self.discover_tracks.is_empty(),
            ScSection::Likes => self.likes_busy,
            ScSection::Playlists => {
                if self.open_playlist.is_some() {
                    self.playlist_tracks_busy
                } else {
                    self.playlists_busy
                }
            }
        }
    }

    pub fn current_tracks(&self) -> Option<&[ScTrackItem]> {
        match self.section {
            ScSection::Search => Some(&self.search_tracks),
            ScSection::Discover => Some(&self.discover_tracks),
            ScSection::Likes => Some(&self.likes_tracks),
            ScSection::Playlists => self
                .open_playlist
                .as_ref()
                .map(|(_, _, tracks)| tracks.as_slice()),
        }
    }

    pub fn visible_len(&self) -> usize {
        if self.section == ScSection::Playlists && self.open_playlist.is_none() {
            self.playlists.len()
        } else {
            self.current_tracks().map_or(0, <[ScTrackItem]>::len)
        }
    }

    pub fn clamp_selection(&mut self) {
        let len = self.visible_len();
        if len == 0 {
            self.selected = 0;
            self.scroll = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }
}

impl App {
    pub(super) fn init_sc_tab(&mut self) {
        if !self.sc.session_loaded {
            self.sc.session_loaded = true;
            let _ = self.sc_req_tx.send(ScRequest::LoadSession);
            return;
        }
        self.load_sc_section_if_needed();
    }

    pub fn set_sc_section(&mut self, section: ScSection) {
        if self.sc.section == section {
            if section == ScSection::Playlists && self.sc.open_playlist.is_some() {
                self.sc.open_playlist = None;
                self.sc.selected = 0;
                self.sc.scroll = 0;
            }
            return;
        }
        self.sc.section = section;
        self.sc.selected = 0;
        self.sc.scroll = 0;
        self.sc.error = None;
        self.load_sc_section_if_needed();
    }

    pub fn sc_refresh(&mut self) {
        self.sc.error = None;
        match self.sc.section {
            ScSection::Discover => self.request_sc_discover(false),
            ScSection::Search => {
                if !self.sc.search.as_str().trim().is_empty() {
                    self.submit_sc_search();
                }
            }
            ScSection::Likes => {
                self.sc.likes_loaded = false;
                self.request_sc_likes();
            }
            ScSection::Playlists => {
                if let Some((id, title, _)) = self.sc.open_playlist.clone() {
                    self.request_sc_playlist_tracks(id, title);
                } else {
                    self.sc.playlists_loaded = false;
                    self.request_sc_playlists();
                }
            }
        }
    }

    fn load_sc_section_if_needed(&mut self) {
        match self.sc.section {
            ScSection::Search => {}
            ScSection::Discover => {
                if !self.sc.discover_loaded && self.sc.discover_req.is_none() {
                    self.request_sc_discover(false);
                }
            }
            ScSection::Likes => {
                if self.sc.account.is_some() && !self.sc.likes_loaded && !self.sc.likes_busy {
                    self.request_sc_likes();
                }
            }
            ScSection::Playlists => {
                if self.sc.account.is_some() && !self.sc.playlists_loaded && !self.sc.playlists_busy
                {
                    self.request_sc_playlists();
                }
            }
        }
    }

    pub fn request_sc_discover(&mut self, append: bool) {
        if self.sc.discover_req.is_some() {
            return;
        }
        let next = if append {
            let Some(url) = self.sc.discover_next.clone() else {
                return;
            };
            Some(url)
        } else {
            None
        };
        let request_id = self.alloc_req();
        if self
            .sc_req_tx
            .send(ScRequest::Discover {
                request_id,
                next: next.clone(),
            })
            .is_ok()
        {
            self.sc.discover_req = Some((request_id, next));
        }
    }

    fn reset_sc_discover(&mut self) {
        self.sc.discover_req = None;
        self.sc.discover_tracks.clear();
        self.sc.discover_next = None;
        self.sc.discover_loaded = false;
    }

    fn sc_cache_keep(&self) -> Vec<std::path::PathBuf> {
        [
            self.stream_now_playing.as_ref(),
            self.pending_stream_meta.as_ref(),
        ]
        .into_iter()
        .flatten()
        .filter_map(|meta| match &meta.source {
            crate::core::types::TrackSource::Local(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
    }

    pub fn sc_cache_request(&self, clear: bool) {
        let _ = self.sc_req_tx.send(ScRequest::Cache {
            limit: self.config.sc_cache_limit_mb.clamp(1, 16_384) * 1024 * 1024,
            keep: self.sc_cache_keep(),
            resolving: self.sc.pending_resolve.is_some(),
            clear,
        });
    }

    pub fn set_sc_cache_limit(&mut self, input: &str) -> Result<(), String> {
        let mb = input
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|mb| (1..=16_384).contains(mb))
            .ok_or("Введи размер от 1 до 16384 МиБ")?;
        self.config.sc_cache_limit_mb = mb;
        self.persist_config();
        self.sc_cache_request(false);
        Ok(())
    }

    pub fn move_sc_selection(&mut self, delta: isize) {
        let len = self.sc.visible_len();
        if len == 0 {
            self.sc.selected = 0;
            return;
        }
        let max_idx = len - 1;
        self.sc.selected = (self.sc.selected as isize + delta).clamp(0, max_idx as isize) as usize;
    }

    pub fn sc_back(&mut self) {
        if self.sc.section == ScSection::Playlists && self.sc.open_playlist.is_some() {
            self.sc.open_playlist = None;
            self.sc.selected = 0;
            self.sc.scroll = 0;
        }
    }

    pub fn submit_sc_search(&mut self) {
        let query = self.sc.search.as_str().trim().to_string();
        if query.is_empty() {
            return;
        }
        self.sc.selected = 0;
        self.sc.scroll = 0;
        self.sc.error = None;
        if self.sc.section == ScSection::Playlists
            && !query.starts_with("http://")
            && !query.starts_with("https://")
        {
            self.sc.open_playlist = None;
            self.sc.playlists_busy = true;
            let request_id = self.alloc_req();
            self.sc.playlists_req = Some(request_id);
            let _ = self
                .sc_req_tx
                .send(ScRequest::SearchPlaylists { request_id, query });
            return;
        }
        self.sc.section = ScSection::Search;
        self.sc.search_busy = true;
        let request_id = self.alloc_req();
        self.sc.search_req = Some(request_id);
        let _ = self
            .sc_req_tx
            .send(ScRequest::SearchTracks { request_id, query });
    }

    fn request_sc_likes(&mut self) {
        if self.sc.account.is_none() {
            self.sc.error = Some("Войди в SoundCloud (L), чтобы открыть лайки".into());
            return;
        }
        let request_id = self.alloc_req();
        self.sc.likes_busy = true;
        self.sc.likes_req = Some(request_id);
        let _ = self.sc_req_tx.send(ScRequest::LoadLikes { request_id });
    }

    fn request_sc_playlists(&mut self) {
        if self.sc.account.is_none() {
            self.sc.error = Some(
                "Войди в SoundCloud (L) для своих коллекций или введи запрос через / для поиска плейлистов"
                    .into(),
            );
            return;
        }
        let request_id = self.alloc_req();
        self.sc.playlists_busy = true;
        self.sc.playlists_req = Some(request_id);
        let _ = self
            .sc_req_tx
            .send(ScRequest::LoadUserPlaylists { request_id });
    }

    fn request_sc_playlist_tracks(&mut self, playlist_id: String, title: String) {
        let request_id = self.alloc_req();
        self.sc.playlist_tracks_busy = true;
        self.sc.playlist_tracks_req = Some(request_id);
        self.sc.open_playlist = Some((playlist_id.clone(), title.clone(), Vec::new()));
        self.sc.selected = 0;
        self.sc.scroll = 0;
        let _ = self.sc_req_tx.send(ScRequest::LoadPlaylistTracks {
            request_id,
            playlist_id,
            title,
        });
    }

    pub fn sc_activate(&mut self) {
        if self.sc.section == ScSection::Playlists && self.sc.open_playlist.is_none() {
            if let Some(pl) = self.sc.playlists.get(self.sc.selected).cloned() {
                self.request_sc_playlist_tracks(pl.id, pl.title);
            }
            return;
        }
        let Some(tracks) = self.sc.current_tracks().map(|slice| slice.to_vec()) else {
            return;
        };
        if tracks.is_empty() {
            return;
        }
        let start = self.sc.selected.min(tracks.len() - 1);
        let entries: Vec<_> = tracks
            .into_iter()
            .map(|item| (item.track_id(), QueueSource::SoundCloud(item)))
            .collect();
        self.start_queue(entries, start, true, None, false);
    }

    pub(super) fn reset_sc_resolve_state(&mut self) {
        self.sc.retried_entry = None;
        self.sc.skip_chain = 0;
    }

    pub(super) fn resolve_sc_current(
        &mut self,
        entry_id: QueueEntryId,
        item: &ScTrackItem,
        intent: OpenIntent,
    ) {
        let request_id = self.alloc_req();
        self.sc.pending_resolve = Some((
            request_id,
            entry_id,
            self.queue.revision,
            intent,
            std::time::Instant::now(),
        ));
        self.set_status(format!("SoundCloud: загрузка «{}»…", item.title));
        let _ = self.sc_req_tx.send(ScRequest::ResolveTrack {
            request_id,
            item: item.clone(),
            keep: self.sc_cache_keep(),
        });
    }

    pub fn open_sc_auth_dialog(&mut self) {
        self.hitboxes.invalidate();
        self.search_focused = false;
        if self.sc.account.is_some() {
            self.sc.auth_dialog = Some(ScAuthDialog::AccountMenu);
        } else {
            self.sc.auth_dialog = Some(ScAuthDialog::TokenInput {
                input: TextField::default(),
                status: "Вставь oauth_token и oauth_refresh_token (cookies soundcloud.com) через пробел и нажми Enter".into(),
            });
        }
    }

    pub fn submit_sc_auth_dialog(&mut self) {
        enum Action {
            SignIn(String),
            SignOut,
            None,
        }
        let action = match &mut self.sc.auth_dialog {
            Some(ScAuthDialog::TokenInput { input, status }) => {
                let token = input.as_str().trim().to_string();
                *status = "Проверяю токен SoundCloud…".into();
                Action::SignIn(token)
            }
            Some(ScAuthDialog::AccountMenu) => Action::SignOut,
            None => Action::None,
        };
        match action {
            Action::SignIn(token) => {
                let _ = self.sc_req_tx.send(ScRequest::SignInWithToken { token });
            }
            Action::SignOut => {
                let _ = self.sc_req_tx.send(ScRequest::SignOut);
                self.sc.auth_dialog = None;
                self.hitboxes.invalidate();
            }
            Action::None => {}
        }
    }

    pub fn close_sc_auth_dialog(&mut self) {
        self.sc.auth_dialog = None;
        self.hitboxes.invalidate();
    }

    pub(super) fn poll_sc(&mut self) {
        while let Ok(response) = self.sc_res_rx.try_recv() {
            match response {
                ScResponse::SessionRestored(user) => {
                    let was_discovering = self.sc.discover_req.is_some() || self.sc.discover_loaded;
                    if user.is_some() && was_discovering {
                        self.reset_sc_discover();
                    }
                    self.sc.account = user;
                    if self.active_tab == SourceTab::SoundCloud {
                        self.load_sc_section_if_needed();
                    }
                }
                ScResponse::SignedIn(user) => {
                    self.reset_sc_discover();
                    let name = user.username.clone();
                    self.sc.account = Some(user);
                    self.sc.auth_dialog = None;
                    self.sc.error = None;
                    self.sc.likes_loaded = false;
                    self.sc.playlists_loaded = false;
                    self.hitboxes.invalidate();
                    self.set_status(format!("SoundCloud: вошли как {name}"));
                    if self.active_tab == SourceTab::SoundCloud {
                        self.load_sc_section_if_needed();
                    }
                }
                ScResponse::SignedOut => {
                    self.reset_sc_discover();
                    self.sc.account = None;
                    self.sc.likes_tracks.clear();
                    self.sc.likes_loaded = false;
                    self.sc.playlists.clear();
                    self.sc.playlists_loaded = false;
                    self.sc.open_playlist = None;
                    self.sc.clamp_selection();
                    self.set_status("SoundCloud: вышли из аккаунта");
                    if self.active_tab == SourceTab::SoundCloud {
                        self.load_sc_section_if_needed();
                    }
                }
                ScResponse::AuthError(message) => {
                    if let Some(ScAuthDialog::TokenInput { status, .. }) = &mut self.sc.auth_dialog
                    {
                        *status = message;
                    } else {
                        self.set_status(message);
                    }
                }
                ScResponse::SearchTracksResults { request_id, result } => {
                    if self.sc.search_req != Some(request_id) {
                        continue;
                    }
                    self.sc.search_busy = false;
                    match result {
                        Ok(tracks) => {
                            self.sc.error = None;
                            self.sc.search_tracks = tracks;
                            self.sc.selected = 0;
                            self.sc.scroll = 0;
                        }
                        Err(err) => {
                            self.sc.error = Some(err.clone());
                            self.set_status(err);
                        }
                    }
                }
                ScResponse::DiscoverResults { request_id, result } => {
                    let Some((_, requested)) =
                        self.sc.discover_req.take_if(|(id, _)| *id == request_id)
                    else {
                        continue;
                    };
                    match result {
                        Ok((tracks, next)) => {
                            if requested.is_none() {
                                self.sc.discover_tracks.clear();
                                self.sc.selected = 0;
                                self.sc.scroll = 0;
                            }
                            add_diverse_page(&mut self.sc.discover_tracks, tracks);
                            self.sc.discover_next =
                                next.filter(|next| Some(next) != requested.as_ref());
                            self.sc.discover_loaded = true;
                            self.sc.error = None;
                            self.sc.clamp_selection();
                        }
                        Err(message) if self.sc.discover_tracks.is_empty() => {
                            self.sc.error = Some(message)
                        }
                        Err(message) => self.set_status(message),
                    }
                }
                ScResponse::CacheStats { stats, cleared } => {
                    self.sc.cache_stats = Some(stats);
                    if let Some(failed) = cleared {
                        self.set_status(if failed == 0 {
                            format!("Кэш очищен · осталось {} файлов", stats.files)
                        } else {
                            format!("Кэш очищен частично · не удалось убрать {failed} файлов")
                        });
                    }
                }
                ScResponse::LikesResults { request_id, result } => {
                    if self.sc.likes_req != Some(request_id) {
                        continue;
                    }
                    self.sc.likes_busy = false;
                    match result {
                        Ok(tracks) => {
                            self.sc.error = None;
                            self.sc.likes_loaded = true;
                            self.sc.likes_tracks = tracks;
                            self.sc.clamp_selection();
                        }
                        Err(err) => {
                            self.sc.error = Some(err.clone());
                            self.set_status(err);
                        }
                    }
                }
                ScResponse::PlaylistsResults { request_id, result } => {
                    if self.sc.playlists_req != Some(request_id) {
                        continue;
                    }
                    self.sc.playlists_busy = false;
                    match result {
                        Ok(playlists) => {
                            self.sc.error = None;
                            self.sc.playlists_loaded = true;
                            self.sc.playlists = playlists;
                            self.sc.clamp_selection();
                        }
                        Err(err) => {
                            self.sc.error = Some(err.clone());
                            self.set_status(err);
                        }
                    }
                }
                ScResponse::PlaylistTracksResults {
                    request_id,
                    playlist_id,
                    title,
                    result,
                } => {
                    if self.sc.playlist_tracks_req != Some(request_id) {
                        continue;
                    }
                    self.sc.playlist_tracks_busy = false;
                    match result {
                        Ok(tracks) => {
                            self.sc.error = None;
                            self.sc.open_playlist = Some((playlist_id, title, tracks));
                            self.sc.selected = 0;
                            self.sc.scroll = 0;
                        }
                        Err(err) => {
                            self.sc.error = Some(err.clone());
                            self.set_status(err);
                        }
                    }
                }
                ScResponse::TrackResolved {
                    request_id,
                    item,
                    result,
                } => {
                    let Some((pending_req, entry_id, revision, intent, started)) =
                        self.sc.pending_resolve
                    else {
                        continue;
                    };
                    if pending_req != request_id {
                        continue;
                    }
                    self.sc.pending_resolve = None;
                    if revision != self.queue.revision {
                        continue;
                    }
                    let Some(entry) = self.queue.current().cloned() else {
                        continue;
                    };
                    if entry.id != entry_id {
                        continue;
                    }
                    self.resolve_ms = Some(started.elapsed().as_millis());
                    match result {
                        Ok(ResolvedScAudio::Stream { url, ext, codec }) => {
                            let meta = item.to_stream_meta(url, ext, codec);
                            let playable = Playable::from(&meta);
                            self.pending_stream_meta = Some(meta);
                            self.send_playable(&entry, playable, intent);
                        }
                        Ok(ResolvedScAudio::CachedFile { path, ext, codec }) => {
                            let meta = item.to_cached_meta(path, ext, codec);
                            let playable = Playable::from(&meta);
                            self.pending_stream_meta = Some(meta);
                            self.send_playable(&entry, playable, intent);
                        }
                        Err(err) => {
                            self.handle_sc_resolve_error(&item, &entry, err, intent);
                        }
                    }
                }
            }
        }
    }

    fn handle_sc_resolve_error(
        &mut self,
        item: &ScTrackItem,
        entry: &crate::core::queue::QueueEntry,
        error: String,
        intent: OpenIntent,
    ) {
        let failure = ScResolveFailure::classify(&error);
        if failure.retryable() && self.sc.retried_entry != Some(entry.id) {
            self.sc.retried_entry = Some(entry.id);
            self.resolve_sc_current(entry.id, item, intent);
            self.set_status(format!("SoundCloud: повторная попытка — «{}»…", item.title));
            return;
        }
        self.sc.retried_entry = None;
        let notice = format!("Пропущен: {} — {}", item.title, failure.label());
        if self.sc.skip_chain < self.queue.len() {
            self.sc.skip_chain += 1;
        }
        if let Some(pos) = self.queue.next(self.config.repeat, false)
            && self.sc.skip_chain < self.queue.len()
        {
            self.revoke_prime();
            self.advance_to(pos);
            self.set_status(notice);
        } else {
            self.stop_from_media();
            self.set_status("В очереди нет воспроизводимых треков");
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScResolveFailure {
    DrmOrUnavailable,
    AccessDenied,
    NotFound,
    Temporary,
    Other,
}

impl ScResolveFailure {
    fn classify(message: &str) -> Self {
        if message.contains("DRM")
            || message.contains("Go+")
            || message.contains("не отдал доступный поток")
        {
            Self::DrmOrUnavailable
        } else if message.contains("требуется вход") || message.contains("доступ ограничен") {
            Self::AccessDenied
        } else if message.contains("не найдены") || message.contains("Некорректный ID трека") {
            Self::NotFound
        } else if let Some(code) = message
            .strip_prefix("SoundCloud: HTTP ")
            .and_then(|code| code.trim().parse::<u16>().ok())
        {
            if code == 429 || (500..600).contains(&code) {
                Self::Temporary
            } else {
                Self::Other
            }
        } else if message.contains("недоступен")
            || message.contains("Не удалось прочитать ответ")
            || message.contains("Попробуй позже")
            || message.contains("слишком много запросов")
            || message.contains("отклонил запрос")
            || message.contains("Некорректный JSON")
            || message.contains("Не удалось получить client_id")
            || message.contains("Не удалось открыть поток")
            || message.contains("вернул URL потока")
        {
            Self::Temporary
        } else {
            Self::Other
        }
    }

    fn retryable(self) -> bool {
        matches!(self, Self::Temporary)
    }

    fn label(self) -> &'static str {
        match self {
            Self::DrmOrUnavailable => "DRM/недоступен",
            Self::AccessDenied => "доступ ограничен",
            Self::NotFound => "не найден",
            Self::Temporary => "ошибка сети",
            Self::Other => "ошибка",
        }
    }
}

fn add_diverse_page(existing: &mut Vec<ScTrackItem>, page: Vec<ScTrackItem>) {
    use std::collections::{HashSet, VecDeque};
    let mut ids: HashSet<_> = existing.iter().map(|item| item.id.clone()).collect();
    let mut buckets: Vec<(String, VecDeque<ScTrackItem>)> = Vec::new();
    for item in page {
        if !ids.insert(item.id.clone()) {
            continue;
        }
        let author = item.artist.to_lowercase();
        if let Some((_, bucket)) = buckets.iter_mut().find(|(name, _)| *name == author) {
            bucket.push_back(item);
        } else {
            buckets.push((author, VecDeque::from([item])));
        }
    }
    if let Some(last) = existing.last() {
        let name = last.artist.to_lowercase();
        if let Some(index) = buckets.iter().position(|(author, _)| *author == name) {
            let bucket = buckets.remove(index);
            buckets.push(bucket);
        }
    }
    while !buckets.is_empty() {
        for (_, bucket) in &mut buckets {
            existing.extend(bucket.pop_front());
        }
        buckets.retain(|(_, bucket)| !bucket.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::core::types::{AudioCommand, RepeatMode};

    fn sc_track(id: &str, title: &str) -> ScTrackItem {
        ScTrackItem {
            id: id.into(),
            title: title.into(),
            artist: "Artist".into(),
            duration_ms: None,
            artwork_url: None,
            permalink_url: None,
        }
    }

    fn sc_app() -> (
        App,
        crossbeam_channel::Receiver<AudioCommand>,
        crossbeam_channel::Receiver<ScRequest>,
        crossbeam_channel::Sender<ScResponse>,
    ) {
        let (mut app, audio, _) = App::for_test(AppConfig::default());
        let (req_tx, req_rx) = crossbeam_channel::unbounded();
        let (res_tx, res_rx) = crossbeam_channel::unbounded();
        app.sc_req_tx = req_tx;
        app.sc_res_rx = res_rx;
        (app, audio, req_rx, res_tx)
    }

    fn start_sc_queue(app: &mut App, tracks: &[ScTrackItem]) {
        let entries = tracks
            .iter()
            .cloned()
            .map(|item| (item.track_id(), QueueSource::SoundCloud(item)))
            .collect();
        app.start_queue(entries, 0, true, None, false);
    }

    fn fail_sc(
        app: &mut App,
        res_tx: &crossbeam_channel::Sender<ScResponse>,
        request: ScRequest,
        message: &str,
    ) -> ScTrackItem {
        let ScRequest::ResolveTrack {
            request_id, item, ..
        } = request
        else {
            panic!("expected ResolveTrack");
        };
        res_tx
            .send(ScResponse::TrackResolved {
                request_id,
                item: item.clone(),
                result: Err(message.into()),
            })
            .unwrap();
        app.tick(0.0);
        item
    }

    #[test]
    fn drm_track_is_skipped_with_a_notice_and_the_next_track_plays() {
        let (mut app, audio, req_rx, res_tx) = sc_app();
        let tracks = [sc_track("1", "Locked"), sc_track("2", "Playable")];
        start_sc_queue(&mut app, &tracks);
        let first = req_rx.try_recv().unwrap();
        fail_sc(
            &mut app,
            &res_tx,
            first,
            "SoundCloud не отдал доступный поток для этого трека (возможно, DRM или Go+)",
        );
        let status = app.status_msg.as_ref().unwrap().0.as_str();
        assert_eq!(status, "Пропущен: Locked — DRM/недоступен");
        assert_eq!(app.queue.current().unwrap().track_id, tracks[1].track_id());

        let ScRequest::ResolveTrack {
            request_id, item, ..
        } = req_rx.try_recv().unwrap()
        else {
            panic!("expected ResolveTrack for the next track");
        };
        assert_eq!(item.id, "2");
        res_tx
            .send(ScResponse::TrackResolved {
                request_id,
                item,
                result: Ok(ResolvedScAudio::Stream {
                    url: "https://cdn.example/stream.mp3".into(),
                    ext: "mp3".into(),
                    codec: "mp3".into(),
                }),
            })
            .unwrap();
        app.tick(0.0);
        assert!(matches!(audio.try_recv(), Ok(AudioCommand::Open { .. })));
        assert_eq!(
            app.status_msg.as_ref().unwrap().0,
            "Пропущен: Locked — DRM/недоступен"
        );
    }

    #[test]
    fn a_queue_of_only_unplayable_tracks_stops_instead_of_looping() {
        let (mut app, audio, req_rx, res_tx) = sc_app();
        app.config.repeat = RepeatMode::All;
        let tracks = [
            sc_track("1", "Locked 1"),
            sc_track("2", "Locked 2"),
            sc_track("3", "Locked 3"),
        ];
        start_sc_queue(&mut app, &tracks);
        for track in &tracks {
            let item = fail_sc(
                &mut app,
                &res_tx,
                req_rx.try_recv().unwrap(),
                "SoundCloud не отдал доступный поток для этого трека (возможно, DRM или Go+)",
            );
            assert_eq!(item.id, track.id);
        }
        assert!(req_rx.try_recv().is_err(), "must not wrap forever");
        assert!(app.sc.pending_resolve.is_none());
        assert_eq!(
            app.status_msg.as_ref().unwrap().0,
            "В очереди нет воспроизводимых треков"
        );
        assert!(matches!(audio.try_recv(), Ok(AudioCommand::Stop)));
    }

    #[test]
    fn temporary_network_error_retries_once_then_skips() {
        let (mut app, _audio, req_rx, res_tx) = sc_app();
        let tracks = [sc_track("1", "Flaky"), sc_track("2", "Playable")];
        start_sc_queue(&mut app, &tracks);
        let first = req_rx.try_recv().unwrap();
        fail_sc(
            &mut app,
            &res_tx,
            first,
            "SoundCloud недоступен. Проверь интернет или VPN",
        );
        assert!(app.status_msg.as_ref().unwrap().0.contains("повторная попытка"));
        let ScRequest::ResolveTrack { item, .. } = req_rx.try_recv().unwrap() else {
            panic!("expected retry");
        };
        assert_eq!(item.id, "1");
        assert_eq!(app.queue.current().unwrap().track_id, tracks[0].track_id());
        let retry = ScRequest::ResolveTrack {
            request_id: app.sc.pending_resolve.unwrap().0,
            item,
            keep: Vec::new(),
        };
        fail_sc(
            &mut app,
            &res_tx,
            retry,
            "SoundCloud недоступен. Проверь интернет или VPN",
        );
        assert_eq!(
            app.status_msg.as_ref().unwrap().0,
            "Пропущен: Flaky — ошибка сети"
        );
        let ScRequest::ResolveTrack { item, .. } = req_rx.try_recv().unwrap() else {
            panic!("expected next track after exhausted retry");
        };
        assert_eq!(item.id, "2");
        assert_eq!(app.queue.current().unwrap().track_id, tracks[1].track_id());
    }

    #[test]
    fn classifies_sc_resolve_errors() {
        assert_eq!(
            ScResolveFailure::classify(
                "SoundCloud не отдал доступный поток для этого трека (возможно, DRM или Go+)"
            ),
            ScResolveFailure::DrmOrUnavailable
        );
        assert_eq!(
            ScResolveFailure::classify("SoundCloud: требуется вход (L) или доступ ограничен"),
            ScResolveFailure::AccessDenied
        );
        assert_eq!(
            ScResolveFailure::classify("SoundCloud: HTTP 503"),
            ScResolveFailure::Temporary
        );
        assert_eq!(
            ScResolveFailure::classify("SoundCloud: HTTP 404"),
            ScResolveFailure::Other
        );
    }

    #[test]
    fn new_discover_page_deduplicates_and_interleaves_authors() {
        let item = |id: &str, artist: &str| ScTrackItem {
            id: id.into(),
            artist: artist.into(),
            title: id.into(),
            duration_ms: None,
            artwork_url: None,
            permalink_url: None,
        };
        let mut tracks = vec![item("1", "A")];
        add_diverse_page(
            &mut tracks,
            vec![
                item("1", "A"),
                item("2", "A"),
                item("3", "a"),
                item("4", "B"),
                item("5", "B"),
            ],
        );
        assert_eq!(
            tracks
                .iter()
                .map(|track| track.id.as_str())
                .collect::<Vec<_>>(),
            ["1", "4", "2", "5", "3"]
        );
    }
}
