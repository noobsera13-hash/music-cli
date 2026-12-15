use super::App;
use super::transport::OpenIntent;
use crate::core::queue::{QueueEntryId, QueueSource};
use crate::core::types::{Playable, RequestId, SourceTab};
use crate::core::ym::model::{DeviceCode, YmAccountInfo, YmPlaylist, YmSection, YmTrackItem};
use crate::core::ym::worker::{YmRequest, YmResponse};
use crate::ui::text_input::TextField;

pub enum YmAuthDialog {
    DeviceCode {
        request_id: RequestId,
        code: Option<DeviceCode>,
        status: String,
    },
    TokenInput {
        input: TextField,
        status: String,
    },
    AccountMenu,
}

#[derive(Default)]
pub struct YmState {
    pub section: YmSection,
    pub account: Option<YmAccountInfo>,
    pub auth_dialog: Option<YmAuthDialog>,
    pub search: TextField,
    pub search_tracks: Vec<YmTrackItem>,
    search_req: Option<(RequestId, String)>,

    pub wave_tracks: Vec<YmTrackItem>,
    pub wave_batch_id: Option<String>,
    wave_batches: std::collections::HashMap<u64, String>,
    wave_waiting: Option<(QueueEntryId, u64)>,
    wave_started: Option<QueueEntryId>,
    empty_wave_refills: u8,
    pub wave_busy: bool,
    pub wave_req: Option<RequestId>,
    pub playing_wave: bool,

    pub likes_tracks: Vec<YmTrackItem>,
    all_likes: Vec<YmTrackItem>,
    pub show_all_likes: bool,
    like_req: Option<RequestId>,
    pub likes_loaded: bool,
    pub likes_busy: bool,
    pub likes_req: Option<RequestId>,

    pub playlists: Vec<YmPlaylist>,
    pub playlists_loaded: bool,
    pub playlists_busy: bool,
    pub playlists_req: Option<RequestId>,

    pub open_playlist: Option<(u32, String, Vec<YmTrackItem>)>,
    pub playlist_tracks_busy: bool,
    pub playlist_tracks_req: Option<RequestId>,

    pub selected: usize,
    pub scroll: usize,
    errors: [Option<String>; YmSection::ALL.len()],
    pub(super) pending_resolve:
        Option<(RequestId, QueueEntryId, u64, OpenIntent, std::time::Instant)>,
    pub(super) session_loaded: bool,
}

impl YmState {
    pub fn error(&self) -> Option<&str> {
        self.errors[self.section.index()].as_deref()
    }

    fn loaded(&mut self, section: YmSection, reset_cursor: bool) {
        self.errors[section.index()] = None;
        if self.section == section && reset_cursor {
            self.selected = 0;
            self.scroll = 0;
        }
    }

    pub fn is_busy(&self) -> bool {
        match self.section {
            YmSection::Wave => self.wave_busy,
            YmSection::Likes => self.likes_busy,
            YmSection::Playlists => {
                if self.open_playlist.is_some() {
                    self.playlist_tracks_busy
                } else {
                    self.playlists_busy
                }
            }
            YmSection::Search => self.search_req.is_some(),
        }
    }

    pub fn current_tracks(&self) -> Option<&[YmTrackItem]> {
        if self.is_busy() || self.error().is_some() {
            return None;
        }
        match self.section {
            YmSection::Wave => Some(&self.wave_tracks),
            YmSection::Likes => Some(&self.likes_tracks),
            YmSection::Playlists => self
                .open_playlist
                .as_ref()
                .map(|(_, _, tracks)| tracks.as_slice()),
            YmSection::Search => Some(&self.search_tracks),
        }
    }

    pub fn visible_len(&self) -> usize {
        if self.is_busy() || self.error().is_some() {
            0
        } else if self.section == YmSection::Playlists && self.open_playlist.is_none() {
            self.playlists.len()
        } else {
            self.current_tracks().map_or(0, <[YmTrackItem]>::len)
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
    fn ym_load_failed(&mut self, section: YmSection, message: String) {
        if self.active_tab == SourceTab::Yandex && self.ym.section == section {
            self.set_status(&message);
        }
        self.ym.errors[section.index()] = Some(message);
    }

    pub(super) fn init_ym_tab(&mut self) {
        if !self.ym.session_loaded {
            self.ym.session_loaded = true;
            let _ = self.ym_req_tx.send(YmRequest::LoadSession);
            return;
        }
        self.load_ym_section_if_needed();
    }

    pub fn set_ym_section(&mut self, section: YmSection) {
        if self.ym.section == section {
            self.ym_back();
            return;
        }
        self.ym.section = section;
        self.ym.selected = 0;
        self.ym.scroll = 0;
        self.load_ym_section_if_needed();
    }

    pub fn ym_refresh(&mut self) {
        self.ym.errors[self.ym.section.index()] = None;
        match self.ym.section {
            YmSection::Wave => {
                self.ym.empty_wave_refills = 0;
                self.request_ym_wave(self.ym.playing_wave);
            }
            YmSection::Likes => {
                self.ym.likes_loaded = false;
                self.request_ym_likes();
            }
            YmSection::Playlists => {
                if let Some((kind, title, _)) = self.ym.open_playlist.clone() {
                    self.request_ym_playlist_tracks(kind, title);
                } else {
                    self.ym.playlists_loaded = false;
                    self.request_ym_playlists();
                }
            }
            YmSection::Search => {
                if !self.ym.search.as_str().trim().is_empty() {
                    self.submit_ym_search();
                }
            }
        }
    }

    fn load_ym_section_if_needed(&mut self) {
        match self.ym.section {
            YmSection::Wave => {
                if self.ym.account.is_some() && self.ym.wave_tracks.is_empty() && !self.ym.wave_busy
                {
                    self.request_ym_wave(false);
                }
            }
            YmSection::Likes => {
                if self.ym.account.is_some() && !self.ym.likes_loaded && !self.ym.likes_busy {
                    self.request_ym_likes();
                }
            }
            YmSection::Playlists => {
                if self.ym.account.is_some() && !self.ym.playlists_loaded && !self.ym.playlists_busy
                {
                    self.request_ym_playlists();
                }
            }
            YmSection::Search => {}
        }
    }

    pub fn move_ym_selection(&mut self, delta: isize) {
        let len = self.ym.visible_len();
        if len == 0 {
            self.ym.selected = 0;
            return;
        }
        let max_idx = len - 1;
        self.ym.selected = (self.ym.selected as isize + delta).clamp(0, max_idx as isize) as usize;
    }

    pub fn ym_back(&mut self) {
        if self.ym.section == YmSection::Playlists && self.ym.open_playlist.is_some() {
            self.ym.open_playlist = None;
            self.ym.playlist_tracks_req = None;
            self.ym.playlist_tracks_busy = false;
            self.ym.loaded(YmSection::Playlists, true);
            self.hitboxes.invalidate();
        }
    }

    pub fn submit_ym_search(&mut self) {
        let query = self.ym.search.as_str().trim().to_string();
        if query.is_empty() {
            return;
        }
        self.ym.section = YmSection::Search;
        if self
            .ym
            .search_req
            .as_ref()
            .is_some_and(|(_, text)| text == &query)
        {
            return;
        }
        self.ym.search_tracks.clear();
        self.ym.loaded(YmSection::Search, true);
        self.hitboxes.invalidate();
        let request_id = self.alloc_req();
        self.ym.search_req = Some((request_id, query.clone()));
        if self
            .ym_req_tx
            .send(YmRequest::Search { request_id, query })
            .is_err()
        {
            self.ym.search_req = None;
            self.ym_load_failed(
                YmSection::Search,
                "Поиск Яндекс Музыки прервался. Перезапусти плеер".into(),
            );
        }
    }

    fn request_ym_wave(&mut self, append: bool) {
        if self.ym.account.is_none() {
            self.ym_load_failed(
                YmSection::Wave,
                "Войди в Яндекс Музыку (L), чтобы включить «Мою волну»".into(),
            );
            return;
        }
        if self.ym.wave_busy {
            return;
        }
        let request_id = self.alloc_req();
        self.ym.wave_busy = true;
        self.ym.wave_req = Some(request_id);
        let queue = if append {
            self.ym
                .wave_tracks
                .iter()
                .rev()
                .take(200)
                .map(YmTrackItem::api_id)
                .collect()
        } else {
            Vec::new()
        };
        let _ = self.ym_req_tx.send(YmRequest::LoadWave {
            request_id,
            queue,
            append,
        });
    }

    fn filter_ym_likes(&mut self) {
        self.ym.likes_tracks = self
            .ym
            .all_likes
            .iter()
            .filter(|item| self.ym.show_all_likes || item.is_music())
            .cloned()
            .collect();
        if self.ym.section == YmSection::Likes {
            self.ym.clamp_selection();
        }
    }

    pub fn toggle_ym_likes_filter(&mut self) {
        self.ym.show_all_likes = !self.ym.show_all_likes;
        self.filter_ym_likes();
        self.hitboxes.invalidate();
    }

    pub fn ym_like_selected(&mut self, unlike: bool) {
        if self.ym.account.is_none() {
            self.set_status("Для лайков войди в Яндекс Музыку (L)");
            return;
        }
        let Some(item) = self
            .ym
            .current_tracks()
            .and_then(|tracks| tracks.get(self.ym.selected))
            .cloned()
        else {
            return;
        };
        if item.kind.as_deref() == Some("album") {
            self.set_status("Выбери трек, чтобы поставить или снять лайк");
            return;
        }
        if self.ym.like_req.is_some() {
            return;
        }
        let liked = !unlike && !self.ym.all_likes.iter().any(|entry| entry.id == item.id);
        let request_id = self.alloc_req();
        if self
            .ym_req_tx
            .send(YmRequest::SetLiked {
                request_id,
                item,
                liked,
            })
            .is_ok()
        {
            self.ym.like_req = Some(request_id);
        }
    }

    pub(super) fn ym_wave_feedback(&mut self, event: &str) {
        if !self.ym.playing_wave {
            return;
        }
        let Some(entry) = self.queue.current() else {
            return;
        };
        let QueueSource::Yandex(item) = &entry.source else {
            return;
        };
        match event {
            "trackStarted" => {
                if self.ym.wave_started == Some(entry.id) {
                    return;
                }
                self.ym.wave_started = Some(entry.id);
            }
            _ if self.ym.wave_started != Some(entry.id) => return,
            _ => self.ym.wave_started = None,
        }
        let secs = if event == "trackStarted" {
            None
        } else {
            Some(if self.snapshot.track_id == Some(entry.track_id) {
                self.snapshot.position_ms as f64 / 1000.0
            } else {
                0.0
            })
        };
        self.ym_send_feedback(event, item, secs);
    }

    fn ym_send_feedback(&self, event: &str, item: &YmTrackItem, secs: Option<f64>) {
        let Some(batch_id) = self.ym.wave_batches.get(&item.id) else {
            return;
        };
        let _ = self.ym_req_tx.send(YmRequest::WaveFeedback {
            batch_id: Some(batch_id.clone()),
            event_type: event.into(),
            track_id: Some(item.api_id()),
            total_played_seconds: secs,
        });
    }

    pub(super) fn ym_leave_wave(&mut self) {
        self.ym.playing_wave = false;
        self.ym.wave_waiting = None;
        self.ym.wave_started = None;
    }

    pub(super) fn ym_wait_for_wave(&mut self) -> bool {
        if !self.ym.playing_wave || self.ym.empty_wave_refills >= 2 {
            return false;
        }
        let Some(entry) = self.queue.current() else {
            return false;
        };
        self.ym.wave_waiting = Some((entry.id, self.queue.revision));
        self.request_ym_wave(true);
        self.set_status("Моя волна · подбираю следующие треки…");
        true
    }

    fn request_ym_likes(&mut self) {
        if self.ym.account.is_none() {
            self.ym_load_failed(
                YmSection::Likes,
                "Войди в Яндекс Музыку (L), чтобы открыть лайки".into(),
            );
            return;
        }
        let request_id = self.alloc_req();
        self.ym.likes_busy = true;
        self.ym.likes_req = Some(request_id);
        let _ = self.ym_req_tx.send(YmRequest::LoadLikes { request_id });
    }

    fn request_ym_playlists(&mut self) {
        if self.ym.account.is_none() {
            self.ym_load_failed(
                YmSection::Playlists,
                "Войди в Яндекс Музыку (L), чтобы открыть плейлисты".into(),
            );
            return;
        }
        let request_id = self.alloc_req();
        self.ym.playlists_busy = true;
        self.ym.playlists_req = Some(request_id);
        let _ = self.ym_req_tx.send(YmRequest::LoadPlaylists { request_id });
    }

    fn request_ym_playlist_tracks(&mut self, kind: u32, title: String) {
        let request_id = self.alloc_req();
        self.ym.playlist_tracks_busy = true;
        self.ym.playlist_tracks_req = Some(request_id);
        self.ym.open_playlist = Some((kind, title.clone(), Vec::new()));
        self.ym.selected = 0;
        self.ym.scroll = 0;
        let _ = self.ym_req_tx.send(YmRequest::LoadPlaylistTracks {
            request_id,
            kind,
            title,
        });
    }

    pub fn ym_activate(&mut self) {
        if self.ym.is_busy() || self.ym.error().is_some() {
            return;
        }
        if self.ym.section == YmSection::Playlists && self.ym.open_playlist.is_none() {
            if let Some(playlist) = self.ym.playlists.get(self.ym.selected).cloned() {
                self.request_ym_playlist_tracks(playlist.kind, playlist.title);
            }
            return;
        }
        let Some(tracks) = self.ym.current_tracks().map(|slice| slice.to_vec()) else {
            return;
        };
        if tracks.is_empty() {
            return;
        }
        let selected = self.ym.selected.min(tracks.len() - 1);
        let playable = |item: &YmTrackItem| item.kind.as_deref() != Some("album");
        if !playable(&tracks[selected]) {
            self.set_status("Выбери трек для воспроизведения");
            return;
        }
        let start = tracks[..selected]
            .iter()
            .filter(|item| playable(item))
            .count();
        let is_wave = self.ym.section == YmSection::Wave;
        if is_wave {
            self.ym_wave_feedback("skip");
            let _ = self.ym_req_tx.send(YmRequest::WaveFeedback {
                batch_id: self.ym.wave_batch_id.clone(),
                event_type: "radioStarted".into(),
                track_id: None,
                total_played_seconds: None,
            });
        }
        let entries: Vec<_> = tracks
            .into_iter()
            .filter(playable)
            .map(|item| (item.track_id(), QueueSource::Yandex(item)))
            .collect();
        self.start_queue(entries, start, true, None, is_wave);
    }

    pub(super) fn resolve_ym_current(
        &mut self,
        entry_id: QueueEntryId,
        item: &YmTrackItem,
        intent: OpenIntent,
    ) {
        let request_id = self.alloc_req();
        self.ym.pending_resolve = Some((
            request_id,
            entry_id,
            self.queue.revision,
            intent,
            std::time::Instant::now(),
        ));
        self.set_status(format!("Яндекс Музыка: загрузка «{}»…", item.title));
        let _ = self.ym_req_tx.send(YmRequest::ResolveTrack {
            request_id,
            item: item.clone(),
        });
        if self.ym.playing_wave
            && self.queue.remaining() <= 2
            && !self.ym.wave_busy
            && self.ym.empty_wave_refills < 2
        {
            self.request_ym_wave(true);
        }
    }

    fn reset_ym_account_lists(&mut self) {
        self.ym_leave_wave();
        self.ym.errors = Default::default();
        self.ym.search_req = None;
        self.ym.search_tracks.clear();
        self.ym.wave_tracks.clear();
        self.ym.wave_batches.clear();
        self.ym.wave_batch_id = None;
        self.ym.wave_req = None;
        self.ym.wave_busy = false;
        self.ym.likes_req = None;
        self.ym.likes_busy = false;
        self.ym.likes_tracks.clear();
        self.ym.all_likes.clear();
        self.ym.like_req = None;
        self.ym.playlists_req = None;
        self.ym.playlists_busy = false;
        self.ym.playlist_tracks_req = None;
        self.ym.playlist_tracks_busy = false;
        self.ym.open_playlist = None;
        self.ym.pending_resolve = None;
    }

    pub fn open_ym_auth_dialog(&mut self) {
        self.hitboxes.invalidate();
        self.search_focused = false;
        if self.ym.account.is_some() {
            self.ym.auth_dialog = Some(YmAuthDialog::AccountMenu);
        } else {
            self.start_ym_device_auth();
        }
    }

    pub fn start_ym_device_auth(&mut self) {
        let request_id = self.alloc_req();
        self.ym.auth_dialog = Some(YmAuthDialog::DeviceCode {
            request_id,
            code: None,
            status: "Запрашиваю код входа Яндекса…".into(),
        });
        let _ = self
            .ym_req_tx
            .send(YmRequest::StartDeviceAuth { request_id });
    }

    pub fn switch_ym_auth_mode(&mut self) {
        match &self.ym.auth_dialog {
            Some(YmAuthDialog::DeviceCode { .. }) => {
                let _ = self.ym_req_tx.send(YmRequest::CancelDeviceAuth);
                self.ym.auth_dialog = Some(YmAuthDialog::TokenInput {
                    input: TextField::default(),
                    status: "Вставь OAuth-токен Яндекс Музыки и нажми Enter".into(),
                });
            }
            Some(YmAuthDialog::TokenInput { .. }) => {
                self.start_ym_device_auth();
            }
            _ => {}
        }
    }

    pub fn submit_ym_auth_dialog(&mut self) {
        enum Action {
            OpenUrl(String, String),
            SignIn(String),
            SignOut,
            None,
        }
        let action = match &mut self.ym.auth_dialog {
            Some(YmAuthDialog::DeviceCode {
                code: Some(code), ..
            }) => Action::OpenUrl(code.verification_url.clone(), code.user_code.clone()),
            Some(YmAuthDialog::TokenInput { input, status }) => {
                let token = input.as_str().trim().to_string();
                *status = "Проверяю токен…".into();
                Action::SignIn(token)
            }
            Some(YmAuthDialog::AccountMenu) => Action::SignOut,
            _ => Action::None,
        };
        match action {
            Action::OpenUrl(url, user_code) => {
                if open_browser_url(&url) {
                    self.set_status(format!(
                        "Открыл браузер: введи код {user_code} и подтверди вход"
                    ));
                } else {
                    self.set_status(format!("Открой {url} и введи код {user_code}"));
                }
            }
            Action::SignIn(token) => {
                let _ = self.ym_req_tx.send(YmRequest::SignInWithToken { token });
            }
            Action::SignOut => {
                let _ = self.ym_req_tx.send(YmRequest::SignOut);
                self.ym.auth_dialog = None;
                self.hitboxes.invalidate();
            }
            Action::None => {}
        }
    }

    pub fn close_ym_auth_dialog(&mut self) {
        if matches!(self.ym.auth_dialog, Some(YmAuthDialog::DeviceCode { .. })) {
            let _ = self.ym_req_tx.send(YmRequest::CancelDeviceAuth);
        }
        self.ym.auth_dialog = None;
        self.hitboxes.invalidate();
    }

    pub(super) fn poll_ym(&mut self) {
        while let Ok(response) = self.ym_res_rx.try_recv() {
            match response {
                YmResponse::SessionRestored(account) => {
                    self.ym.account = account;
                    if self.active_tab == SourceTab::Yandex {
                        self.load_ym_section_if_needed();
                    }
                }
                YmResponse::DeviceCodeReady { request_id, code } => {
                    if let Some(YmAuthDialog::DeviceCode {
                        request_id: current_id,
                        code: slot,
                        status,
                    }) = &mut self.ym.auth_dialog
                        && *current_id == request_id
                    {
                        *slot = Some(code);
                        *status = "Ожидаю подтверждение в браузере…".into();
                    }
                }
                YmResponse::SignedIn { account, .. } => {
                    let label = account.display_name.clone();
                    let plus = if account.has_plus {
                        " (Плюс)"
                    } else {
                        " (без Плюса — могут быть превью)"
                    };
                    self.reset_ym_account_lists();
                    self.ym.account = Some(account);
                    self.ym.auth_dialog = None;
                    self.ym.likes_loaded = false;
                    self.ym.playlists_loaded = false;
                    self.hitboxes.invalidate();
                    self.set_status(format!("Яндекс Музыка: вошли как {label}{plus}"));
                    if self.active_tab == SourceTab::Yandex {
                        self.load_ym_section_if_needed();
                    }
                }
                YmResponse::SignedOut => {
                    self.reset_ym_account_lists();
                    self.ym.account = None;
                    self.ym.wave_tracks.clear();
                    self.ym.wave_batch_id = None;
                    self.ym.likes_tracks.clear();
                    self.ym.likes_loaded = false;
                    self.ym.playlists.clear();
                    self.ym.playlists_loaded = false;
                    self.ym.open_playlist = None;
                    self.ym.playing_wave = false;
                    self.ym.clamp_selection();
                    self.set_status("Яндекс Музыка: вышли из аккаунта");
                }
                YmResponse::AuthError { message, .. } => match &mut self.ym.auth_dialog {
                    Some(YmAuthDialog::DeviceCode { status, .. })
                    | Some(YmAuthDialog::TokenInput { status, .. }) => {
                        *status = message;
                    }
                    _ => self.set_status(message),
                },
                YmResponse::SearchResults {
                    request_id, tracks, ..
                } => {
                    if self.ym.search_req.as_ref().map(|(id, _)| *id) != Some(request_id) {
                        continue;
                    }
                    self.ym.search_req = None;
                    match tracks {
                        Ok(items) => {
                            self.ym.search_tracks = items;
                            self.ym.loaded(YmSection::Search, true);
                        }
                        Err(err) => self.ym_load_failed(YmSection::Search, err),
                    }
                }
                YmResponse::WaveResults {
                    request_id,
                    append,
                    result,
                } => {
                    if self.ym.wave_req != Some(request_id) {
                        continue;
                    }
                    self.ym.wave_busy = false;
                    match result {
                        Ok((tracks, next_batch)) => {
                            self.ym.loaded(YmSection::Wave, !append);
                            self.ym.wave_batch_id = next_batch.clone();
                            let mut seen: std::collections::HashSet<_> = if append {
                                self.ym.wave_tracks.iter().map(|item| item.id).collect()
                            } else {
                                self.ym.wave_batches.clear();
                                Default::default()
                            };
                            let tracks: Vec<_> = tracks
                                .into_iter()
                                .filter(|item| seen.insert(item.id))
                                .collect();
                            if let Some(batch) = next_batch {
                                self.ym
                                    .wave_batches
                                    .extend(tracks.iter().map(|item| (item.id, batch.clone())));
                            }
                            if append {
                                let had_results = !tracks.is_empty();
                                self.ym.empty_wave_refills = if had_results {
                                    0
                                } else {
                                    self.ym.empty_wave_refills + 1
                                };
                                if self.ym.playing_wave && had_results {
                                    self.queue.append(
                                        tracks
                                            .iter()
                                            .map(|item| {
                                                (item.track_id(), QueueSource::Yandex(item.clone()))
                                            })
                                            .collect(),
                                    );
                                }
                                self.ym.wave_tracks.extend(tracks);
                                if self.ym.wave_waiting
                                    == self
                                        .queue
                                        .current()
                                        .map(|entry| (entry.id, self.queue.revision))
                                    && self.ym.wave_waiting.is_some()
                                {
                                    self.ym.wave_waiting = None;
                                    if had_results {
                                        self.next_track();
                                    } else if !self.ym_wait_for_wave() {
                                        self.set_status(
                                            "Моя волна · новых треков нет. Нажми F5 для обновления",
                                        );
                                    }
                                }
                            } else {
                                self.ym.empty_wave_refills = 0;
                                self.ym.wave_tracks = tracks;
                            }
                        }
                        Err(err) => {
                            self.ym.wave_waiting = None;
                            self.ym_load_failed(YmSection::Wave, err);
                        }
                    }
                }
                YmResponse::LikeChanged {
                    request_id,
                    item,
                    liked,
                    result,
                } => {
                    if self.ym.like_req != Some(request_id) {
                        continue;
                    }
                    self.ym.like_req = None;
                    match result {
                        Ok(()) => {
                            self.ym.all_likes.retain(|entry| entry.id != item.id);
                            if liked {
                                self.ym.all_likes.insert(0, item.clone());
                            }
                            self.filter_ym_likes();
                            if self.ym.playing_wave {
                                self.ym_send_feedback(
                                    if liked { "like" } else { "unlike" },
                                    &item,
                                    None,
                                );
                            }
                            self.set_status(if liked {
                                "Лайк поставлен"
                            } else {
                                "Лайк снят"
                            });
                        }
                        Err(message) => self.set_status(message),
                    }
                }
                YmResponse::LikesResults { request_id, result } => {
                    if self.ym.likes_req != Some(request_id) {
                        continue;
                    }
                    self.ym.likes_busy = false;
                    match result {
                        Ok(tracks) => {
                            self.ym.loaded(YmSection::Likes, false);
                            self.ym.likes_loaded = true;
                            self.ym.all_likes = tracks;
                            self.filter_ym_likes();
                        }
                        Err(err) => self.ym_load_failed(YmSection::Likes, err),
                    }
                }
                YmResponse::PlaylistsResults { request_id, result } => {
                    if self.ym.playlists_req != Some(request_id) {
                        continue;
                    }
                    self.ym.playlists_busy = false;
                    match result {
                        Ok(playlists) => {
                            self.ym.loaded(YmSection::Playlists, false);
                            self.ym.playlists_loaded = true;
                            self.ym.playlists = playlists;
                            if self.ym.section == YmSection::Playlists {
                                self.ym.clamp_selection();
                            }
                        }
                        Err(err) => self.ym_load_failed(YmSection::Playlists, err),
                    }
                }
                YmResponse::PlaylistTracksResults {
                    request_id,
                    kind,
                    title,
                    result,
                } => {
                    if self.ym.playlist_tracks_req != Some(request_id) {
                        continue;
                    }
                    self.ym.playlist_tracks_busy = false;
                    match result {
                        Ok(tracks) => {
                            self.ym.loaded(YmSection::Playlists, true);
                            self.ym.open_playlist = Some((kind, title, tracks));
                        }
                        Err(err) => self.ym_load_failed(YmSection::Playlists, err),
                    }
                }
                YmResponse::TrackResolved {
                    request_id,
                    item,
                    result,
                } => {
                    let Some((pending_req, entry_id, revision, intent, started)) =
                        self.ym.pending_resolve
                    else {
                        continue;
                    };
                    if pending_req != request_id {
                        continue;
                    }
                    self.ym.pending_resolve = None;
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
                        Ok(stream) => {
                            if stream.is_preview {
                                self.set_status(
                                    "Яндекс Музыка: играет 30-сек превью (нужен вход с Яндекс Плюс)",
                                );
                            }
                            let meta = item.to_meta(
                                stream.url,
                                stream.ext,
                                stream.codec,
                                stream.bitrate_kbps,
                            );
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

fn open_browser_url(url: &str) -> bool {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return false;
    }
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .is_ok()
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn().is_ok()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crossbeam_channel::{Receiver, Sender, unbounded};

    fn player() -> (App, Receiver<YmRequest>, Sender<YmResponse>) {
        let (mut app, _, _) = App::for_test(AppConfig::default());
        let (tx, requests) = unbounded();
        let (replies, rx) = unbounded();
        app.ym_req_tx = tx;
        app.ym_res_rx = rx;
        app.active_tab = SourceTab::Yandex;
        (app, requests, replies)
    }

    fn item(id: u64) -> YmTrackItem {
        YmTrackItem {
            id,
            title: format!("Track {id}"),
            artist: "Artist".into(),
            album: String::new(),
            album_id: None,
            duration_ms: None,
            cover_url: None,
            available: true,
            kind: None,
        }
    }

    #[test]
    fn search_never_plays_hidden_results_or_moves_the_cursor_in_likes() {
        let (mut app, requests, replies) = player();
        app.ym.search_tracks.push(item(1));
        app.ym.search.set("another");
        app.submit_ym_search();
        let YmRequest::Search { request_id, .. } = requests.try_recv().unwrap() else {
            panic!("no search request")
        };
        app.ym_activate();
        assert!(app.queue.current().is_none());
        app.ym.likes_tracks = vec![item(1), item(2)];
        app.set_ym_section(YmSection::Likes);
        app.ym.selected = 1;
        app.ym.scroll = 1;
        replies
            .send(YmResponse::SearchResults {
                request_id,
                tracks: Ok(vec![item(3)]),
            })
            .unwrap();
        app.poll_ym();
        assert_eq!((app.ym.selected, app.ym.scroll), (1, 1));
        assert_eq!(app.ym.search_tracks[0].id, 3);
    }

    #[test]
    fn a_late_search_error_stays_in_search_and_duplicate_submissions_are_coalesced() {
        let (mut app, requests, replies) = player();
        app.ym.search.set("old");
        app.submit_ym_search();
        app.submit_ym_search();
        let YmRequest::Search {
            request_id: old, ..
        } = requests.try_recv().unwrap()
        else {
            panic!("no search request")
        };
        assert!(requests.is_empty());
        app.ym.search.set("new");
        app.submit_ym_search();
        let YmRequest::Search { request_id, .. } = requests.try_recv().unwrap() else {
            panic!("no search request")
        };
        replies
            .send(YmResponse::SearchResults {
                request_id: old,
                tracks: Ok(vec![item(1)]),
            })
            .unwrap();
        app.poll_ym();
        assert!(app.ym.is_busy());
        assert!(app.ym.search_tracks.is_empty());
        app.ym.likes_tracks.push(item(2));
        app.set_ym_section(YmSection::Likes);
        replies
            .send(YmResponse::SearchResults {
                request_id,
                tracks: Err("timeout".into()),
            })
            .unwrap();
        app.poll_ym();
        assert!(app.ym.error().is_none());
        assert_eq!(app.ym.visible_len(), 1);
        app.set_ym_section(YmSection::Search);
        assert_eq!(app.ym.error(), Some("timeout"));
        assert!(!app.ym.is_busy());
        drop(requests);
        app.ym_refresh();
        assert!(!app.ym.is_busy());
        assert!(app.ym.error().unwrap().contains("прервался"));
    }

    #[test]
    fn backing_out_ignores_a_late_playlist_response() {
        for use_f3 in [false, true] {
            let (mut app, requests, replies) = player();
            app.set_ym_section(YmSection::Playlists);
            app.request_ym_playlist_tracks(7, "Old".into());
            let YmRequest::LoadPlaylistTracks {
                request_id,
                kind,
                title,
            } = requests.try_recv().unwrap()
            else {
                panic!("no playlist request")
            };
            if use_f3 {
                app.set_ym_section(YmSection::Playlists);
            } else {
                app.ym_back();
            }
            assert!(!app.ym.playlist_tracks_busy);
            replies
                .send(YmResponse::PlaylistTracksResults {
                    request_id,
                    kind,
                    title,
                    result: Ok(vec![item(1)]),
                })
                .unwrap();
            app.poll_ym();
            assert!(app.ym.open_playlist.is_none());
        }
    }
}
