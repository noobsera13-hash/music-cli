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
    pub(super) session_loaded: bool,
}

impl ScState {
    fn loaded(&mut self, section: ScSection, reset_cursor: bool) {
        if self.section != section {
            return;
        }
        self.error = None;
        if reset_cursor {
            self.selected = 0;
            self.scroll = 0;
        } else {
            self.clamp_selection();
        }
    }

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
        if self.is_busy() || self.error.is_some() {
            return None;
        }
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
        if self.is_busy() || self.error.is_some() {
            0
        } else if self.section == ScSection::Playlists && self.open_playlist.is_none() {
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
    fn sc_load_failed(&mut self, section: ScSection, message: String) {
        if self.sc.section == section {
            if self.active_tab == SourceTab::SoundCloud {
                self.set_status(&message);
            }
            self.sc.error = Some(message);
        }
    }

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
            self.sc_back();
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
            self.sc.playlist_tracks_busy = false;
            self.sc.playlist_tracks_req = None;
            self.sc.loaded(ScSection::Playlists, true);
            self.hitboxes.invalidate();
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
            self.sc_back();
            self.sc.playlists.clear();
            self.sc.playlists_busy = true;
            let request_id = self.alloc_req();
            self.sc.playlists_req = Some(request_id);
            let _ = self
                .sc_req_tx
                .send(ScRequest::SearchPlaylists { request_id, query });
            return;
        }
        self.sc.section = ScSection::Search;
        self.sc.search_tracks.clear();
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
        if self.sc.is_busy() || self.sc.error.is_some() {
            return;
        }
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
                status: "Вставь значение cookie oauth_token из soundcloud.com и нажми Enter".into(),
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
                    self.sc.likes_req = None;
                    self.sc.likes_busy = false;
                    self.sc.playlists_req = None;
                    self.sc.playlists_busy = false;
                    self.sc.playlist_tracks_req = None;
                    self.sc.playlist_tracks_busy = false;
                    self.sc.pending_resolve = None;
                    self.sc.error = None;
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
                            self.sc.search_tracks = tracks;
                            self.sc.loaded(ScSection::Search, true);
                        }
                        Err(err) => self.sc_load_failed(ScSection::Search, err),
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
                            }
                            add_diverse_page(&mut self.sc.discover_tracks, tracks);
                            self.sc.discover_next =
                                next.filter(|next| Some(next) != requested.as_ref());
                            self.sc.discover_loaded = true;
                            self.sc.loaded(ScSection::Discover, requested.is_none());
                        }
                        Err(message) if self.sc.discover_tracks.is_empty() => {
                            self.sc_load_failed(ScSection::Discover, message);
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
                            self.sc.likes_loaded = true;
                            self.sc.likes_tracks = tracks;
                            self.sc.loaded(ScSection::Likes, false);
                        }
                        Err(err) => self.sc_load_failed(ScSection::Likes, err),
                    }
                }
                ScResponse::PlaylistsResults { request_id, result } => {
                    if self.sc.playlists_req != Some(request_id) {
                        continue;
                    }
                    self.sc.playlists_busy = false;
                    match result {
                        Ok(playlists) => {
                            self.sc.playlists_loaded = true;
                            self.sc.playlists = playlists;
                            self.sc.loaded(ScSection::Playlists, false);
                        }
                        Err(err) => self.sc_load_failed(ScSection::Playlists, err),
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
                            self.sc.open_playlist = Some((playlist_id, title, tracks));
                            self.sc.loaded(ScSection::Playlists, true);
                        }
                        Err(err) => self.sc_load_failed(ScSection::Playlists, err),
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
                            self.set_status(err);
                        }
                    }
                }
            }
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

    #[test]
    fn late_soundcloud_results_cannot_reopen_a_playlist_or_replace_another_section() {
        let (mut app, _, _) = App::for_test(Default::default());
        let (requests, _rx) = crossbeam_channel::unbounded();
        let (tx, responses) = crossbeam_channel::unbounded();
        app.sc_req_tx = requests;
        app.sc_res_rx = responses;
        app.set_sc_section(ScSection::Playlists);
        app.request_sc_playlist_tracks("id".into(), "Test".into());
        let request_id = app.sc.playlist_tracks_req.unwrap();
        app.sc_back();
        tx.send(ScResponse::PlaylistTracksResults {
            request_id,
            playlist_id: "id".into(),
            title: "Test".into(),
            result: Ok(Vec::new()),
        })
        .unwrap();
        app.poll_sc();
        assert!(app.sc.open_playlist.is_none());
        assert!(!app.sc.playlist_tracks_busy);

        app.set_sc_section(ScSection::Search);
        app.sc.search.set("new");
        app.submit_sc_search();
        let request_id = app.sc.search_req.unwrap();
        assert!(app.sc.current_tracks().is_none());
        app.set_sc_section(ScSection::Likes);
        tx.send(ScResponse::SearchTracksResults {
            request_id,
            result: Err("old search".into()),
        })
        .unwrap();
        app.poll_sc();
        assert!(app.sc.error.is_none());
        assert!(!app.sc.search_busy);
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
