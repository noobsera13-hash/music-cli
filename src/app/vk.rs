use super::App;
use super::transport::OpenIntent;
use crate::core::queue::{QueueEntryId, QueueSource};
use crate::core::types::{Playable, RequestId};
use crate::core::vk::api::OAUTH_SIGN_IN_URL;
use crate::core::vk::model::{VkPlaylist, VkSection, VkTrackItem, VkUser};
use crate::core::vk::worker::{VkRequest, VkResponse};
use crate::ui::text_input::TextField;
use std::time::Instant;

pub enum VkAuthDialog {
    TokenInput { input: TextField, status: String },
    AccountMenu,
}

#[derive(Default)]
pub struct VkState {
    pub section: VkSection,
    pub account: Option<VkUser>,
    pub auth_dialog: Option<VkAuthDialog>,
    pub search: TextField,

    pub my_tracks: Vec<VkTrackItem>,
    pub my_loaded: bool,
    pub my_busy: bool,
    pub my_req: Option<RequestId>,

    pub playlists: Vec<VkPlaylist>,
    pub playlists_loaded: bool,
    pub playlists_busy: bool,
    pub playlists_req: Option<RequestId>,

    pub open_playlist: Option<(String, Vec<VkTrackItem>)>,
    pub playlist_tracks_busy: bool,
    pub playlist_tracks_req: Option<RequestId>,

    pub rec_tracks: Vec<VkTrackItem>,
    pub rec_loaded: bool,
    pub rec_busy: bool,
    pub rec_req: Option<RequestId>,

    pub search_tracks: Vec<VkTrackItem>,
    pub search_busy: bool,
    pub search_req: Option<RequestId>,

    pub selected: usize,
    pub scroll: usize,
    pub error: Option<String>,
    pub(super) pending_resolve: Option<(RequestId, QueueEntryId, u64, OpenIntent, Instant)>,
    pub(super) session_loaded: bool,
}

impl VkState {
    fn finish_load(&mut self, section: VkSection, error: Option<String>) {
        if self.section == section {
            self.error = error;
            self.clamp_selection();
        }
    }

    pub fn is_busy(&self) -> bool {
        match self.section {
            VkSection::MyAudio => self.my_busy,
            VkSection::Playlists => {
                if self.open_playlist.is_some() {
                    self.playlist_tracks_busy
                } else {
                    self.playlists_busy
                }
            }
            VkSection::Recommendations => self.rec_busy,
            VkSection::Search => self.search_busy,
        }
    }

    pub fn current_tracks(&self) -> Option<&[VkTrackItem]> {
        if self.is_busy() || self.error.is_some() {
            return None;
        }
        match self.section {
            VkSection::MyAudio => Some(&self.my_tracks),
            VkSection::Playlists => self
                .open_playlist
                .as_ref()
                .map(|(_, tracks)| tracks.as_slice()),
            VkSection::Recommendations => Some(&self.rec_tracks),
            VkSection::Search => Some(&self.search_tracks),
        }
    }

    pub fn visible_len(&self) -> usize {
        if self.is_busy() || self.error.is_some() {
            0
        } else if self.section == VkSection::Playlists && self.open_playlist.is_none() {
            self.playlists.len()
        } else {
            self.current_tracks().map_or(0, <[VkTrackItem]>::len)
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

    pub fn selected_track(&self) -> Option<&VkTrackItem> {
        self.current_tracks()?.get(self.selected)
    }
}

impl App {
    pub(super) fn init_vk_tab(&mut self) {
        if !self.vk.session_loaded {
            self.vk.session_loaded = true;
            let _ = self.vk_req_tx.send(VkRequest::LoadSession);
            return;
        }
        self.load_vk_section_if_needed();
    }

    pub fn set_vk_section(&mut self, section: VkSection) {
        if self.vk.section == section {
            self.vk_back();
            return;
        }
        self.vk.section = section;
        self.vk.selected = 0;
        self.vk.scroll = 0;
        self.vk.error = None;
        self.load_vk_section_if_needed();
    }

    pub fn vk_open_auth_dialog(&mut self) {
        if self.vk.account.is_some() {
            self.vk.auth_dialog = Some(VkAuthDialog::AccountMenu);
        } else {
            let _ = super::browser::open(OAUTH_SIGN_IN_URL);
            self.vk.auth_dialog = Some(VkAuthDialog::TokenInput {
                input: TextField::default(),
                status: "Открой ссылку в браузере, войди и вставь URL из адресной строки (blank.html#access_token=...) или сам токен."
                    .into(),
            });
        }
    }

    pub fn vk_submit_token(&mut self) {
        let Some(VkAuthDialog::TokenInput { input, status }) = &mut self.vk.auth_dialog else {
            return;
        };
        let raw = input.as_str().trim().to_string();
        if raw.is_empty() {
            *status = "Вставь токен или URL после входа.".into();
            return;
        }
        *status = "Проверка токена VK…".into();
        let _ = self.vk_req_tx.send(VkRequest::LoginToken(raw));
    }

    pub fn vk_logout(&mut self) {
        // Discard pending request IDs too, so late replies cannot restore the old library.
        self.vk = VkState {
            section: self.vk.section,
            session_loaded: true,
            ..Default::default()
        };
        self.hitboxes.invalidate();
        let _ = self.vk_req_tx.send(VkRequest::Logout);
        self.set_status("Выход из VK Музыки выполнен");
    }

    pub fn vk_refresh(&mut self) {
        self.vk.error = None;
        match self.vk.section {
            VkSection::MyAudio => {
                self.vk.my_loaded = false;
                self.request_vk_my_audio();
            }
            VkSection::Playlists => {
                self.vk_back();
                self.vk.playlists_loaded = false;
                self.request_vk_playlists();
            }
            VkSection::Recommendations => {
                self.vk.rec_loaded = false;
                self.request_vk_recommendations();
            }
            VkSection::Search => {
                if !self.vk.search.as_str().trim().is_empty() {
                    self.submit_vk_search();
                }
            }
        }
    }

    pub fn submit_vk_search(&mut self) {
        let query = self.vk.search.as_str().trim().to_string();
        if query.is_empty() {
            return;
        }
        self.vk.section = VkSection::Search;
        self.vk.search_tracks.clear();
        self.vk.selected = 0;
        self.vk.scroll = 0;
        self.vk.error = None;
        let req_id = self.alloc_req();
        self.vk.search_req = Some(req_id);
        self.vk.search_busy = true;
        let _ = self.vk_req_tx.send(VkRequest::Search { req_id, query });
    }

    pub fn vk_back(&mut self) {
        if self.vk.section == VkSection::Playlists && self.vk.open_playlist.is_some() {
            self.vk.open_playlist = None;
            self.vk.playlist_tracks_busy = false;
            self.vk.playlist_tracks_req = None;
            self.vk.error = None;
            self.hitboxes.invalidate();
            self.vk.selected = 0;
            self.vk.scroll = 0;
        }
    }

    pub fn move_vk_selection(&mut self, delta: isize) {
        let len = self.vk.visible_len();
        if len == 0 {
            self.vk.selected = 0;
            return;
        }
        self.vk.selected =
            (self.vk.selected as isize + delta).clamp(0, (len - 1) as isize) as usize;
    }

    pub fn vk_activate_selected(&mut self) {
        if self.vk.account.is_none() {
            self.vk_open_auth_dialog();
            return;
        }
        if self.vk.is_busy() || self.vk.error.is_some() {
            return;
        }
        if self.vk.section == VkSection::Playlists && self.vk.open_playlist.is_none() {
            if let Some(playlist) = self.vk.playlists.get(self.vk.selected).cloned() {
                let req_id = self.alloc_req();
                self.vk.playlist_tracks_req = Some(req_id);
                self.vk.playlist_tracks_busy = true;
                self.vk.open_playlist = Some((playlist.title.clone(), Vec::new()));
                self.vk.selected = 0;
                self.vk.scroll = 0;
                let _ = self
                    .vk_req_tx
                    .send(VkRequest::PlaylistTracks { req_id, playlist });
            }
            return;
        }
        let Some(tracks) = self.vk.current_tracks() else {
            return;
        };
        if self.vk.selected >= tracks.len() {
            return;
        }
        let entries: Vec<_> = tracks
            .iter()
            .cloned()
            .map(|t| (t.track_id(), QueueSource::Vk(t)))
            .collect();
        self.start_queue(entries, self.vk.selected, true, None, false);
    }

    pub fn vk_add_selected_to_my_audio(&mut self) {
        let Some(track) = self.vk.selected_track().cloned() else {
            return;
        };
        let _ = self.vk_req_tx.send(VkRequest::AddAudio { track });
    }

    pub(super) fn resolve_vk_current(
        &mut self,
        entry_id: QueueEntryId,
        track: &VkTrackItem,
        intent: OpenIntent,
    ) {
        let req_id = self.alloc_req();
        self.vk.pending_resolve = Some((
            req_id,
            entry_id,
            self.queue.revision,
            intent,
            Instant::now(),
        ));
        self.set_status(format!("VK: загрузка {} — {}…", track.artist, track.title));
        let _ = self.vk_req_tx.send(VkRequest::ResolveAudio {
            req_id,
            track: track.clone(),
        });
    }

    fn load_vk_section_if_needed(&mut self) {
        if self.vk.account.is_none() {
            return;
        }
        match self.vk.section {
            VkSection::MyAudio if !self.vk.my_loaded && !self.vk.my_busy => {
                self.request_vk_my_audio();
            }
            VkSection::Playlists if !self.vk.playlists_loaded && !self.vk.playlists_busy => {
                self.request_vk_playlists();
            }
            VkSection::Recommendations if !self.vk.rec_loaded && !self.vk.rec_busy => {
                self.request_vk_recommendations();
            }
            _ => {}
        }
    }

    fn request_vk_my_audio(&mut self) {
        let req_id = self.alloc_req();
        self.vk.my_req = Some(req_id);
        self.vk.my_busy = true;
        let _ = self.vk_req_tx.send(VkRequest::MyAudio { req_id });
    }

    fn request_vk_playlists(&mut self) {
        let req_id = self.alloc_req();
        self.vk.playlists_req = Some(req_id);
        self.vk.playlists_busy = true;
        let _ = self.vk_req_tx.send(VkRequest::Playlists { req_id });
    }

    fn request_vk_recommendations(&mut self) {
        let req_id = self.alloc_req();
        self.vk.rec_req = Some(req_id);
        self.vk.rec_busy = true;
        let _ = self.vk_req_tx.send(VkRequest::Recommendations { req_id });
    }

    pub fn poll_vk(&mut self) -> bool {
        let mut changed = false;
        while let Ok(resp) = self.vk_res_rx.try_recv() {
            changed = true;
            match resp {
                VkResponse::SessionLoaded(user) => {
                    self.vk.account = user;
                    if self.vk.account.is_some() {
                        self.load_vk_section_if_needed();
                    }
                }
                VkResponse::LoginResult(Ok(user)) => {
                    let name = user.display_name.clone();
                    self.vk.account = Some(user);
                    self.vk.auth_dialog = None;
                    self.vk.error = None;
                    self.set_status(format!("VK Музыка: вход выполнен ({name})"));
                    self.load_vk_section_if_needed();
                }
                VkResponse::LoginResult(Err(err)) => {
                    if let Some(VkAuthDialog::TokenInput { status, .. }) = &mut self.vk.auth_dialog
                    {
                        *status = err;
                    } else {
                        self.vk.error = Some(err);
                    }
                }
                VkResponse::LoggedOut => {
                    self.vk.account = None;
                }
                VkResponse::MyAudio { req_id, result } if self.vk.my_req == Some(req_id) => {
                    self.vk.my_busy = false;
                    self.vk.my_loaded = result.is_ok();
                    let error = result.map(|tracks| self.vk.my_tracks = tracks).err();
                    self.vk.finish_load(VkSection::MyAudio, error);
                }
                VkResponse::Playlists { req_id, result }
                    if self.vk.playlists_req == Some(req_id) =>
                {
                    self.vk.playlists_busy = false;
                    self.vk.playlists_loaded = result.is_ok();
                    let error = result.map(|playlists| self.vk.playlists = playlists).err();
                    self.vk.finish_load(VkSection::Playlists, error);
                }
                VkResponse::PlaylistTracks {
                    req_id,
                    title,
                    result,
                } if self.vk.playlist_tracks_req == Some(req_id) => {
                    self.vk.playlist_tracks_busy = false;
                    let error = result
                        .map(|tracks| self.vk.open_playlist = Some((title, tracks)))
                        .err();
                    self.vk.finish_load(VkSection::Playlists, error);
                }
                VkResponse::Recommendations { req_id, result }
                    if self.vk.rec_req == Some(req_id) =>
                {
                    self.vk.rec_busy = false;
                    self.vk.rec_loaded = result.is_ok();
                    let error = result.map(|tracks| self.vk.rec_tracks = tracks).err();
                    self.vk.finish_load(VkSection::Recommendations, error);
                }
                VkResponse::Search { req_id, result } if self.vk.search_req == Some(req_id) => {
                    self.vk.search_busy = false;
                    let error = result.map(|tracks| self.vk.search_tracks = tracks).err();
                    self.vk.finish_load(VkSection::Search, error);
                }
                VkResponse::AudioResolved {
                    req_id,
                    track,
                    result,
                } => {
                    let Some((pending_req, entry_id, queue_rev, intent, started)) =
                        self.vk.pending_resolve
                    else {
                        continue;
                    };
                    if pending_req != req_id {
                        continue;
                    }
                    self.vk.pending_resolve = None;
                    if self.queue.revision != queue_rev {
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
                        Ok(resolved) => {
                            let meta =
                                track.to_track_meta(resolved.url, resolved.ext, resolved.headers);
                            let playable = Playable::from(&meta);
                            self.pending_stream_meta = Some(meta);
                            self.send_playable(&entry, playable, intent);
                        }
                        Err(err) => self.set_status(err),
                    }
                }
                VkResponse::AudioAdded(res) => match res {
                    Ok(msg) => {
                        self.vk.my_loaded = false;
                        self.set_status(&msg);
                    }
                    Err(err) => self.set_status(&err),
                },
                _ => {}
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::SourceTab;

    #[test]
    fn a_failed_vk_track_does_not_hide_the_list_or_block_the_next_selection() {
        let (mut app, _, _) = App::for_test(Default::default());
        let (requests, rx) = crossbeam_channel::unbounded();
        let (tx, responses) = crossbeam_channel::unbounded();
        app.vk_req_tx = requests;
        app.vk_res_rx = responses;
        app.active_tab = SourceTab::Vk;
        app.vk.account = Some(VkUser {
            uid: 1,
            display_name: "Test".into(),
        });
        app.vk.my_tracks = (1..=2)
            .map(|audio_id| VkTrackItem {
                owner_id: 1,
                audio_id,
                title: format!("Track {audio_id}"),
                artist: "Test".into(),
                access_key: None,
                duration_ms: None,
                cover_url: None,
                stream_url: None,
                unavailable: false,
            })
            .collect();

        app.vk_activate_selected();
        let VkRequest::ResolveAudio { req_id, track } = rx.try_recv().unwrap() else {
            panic!("expected a VK playback request");
        };
        tx.send(VkResponse::AudioResolved {
            req_id,
            track,
            result: Err("Недоступен".into()),
        })
        .unwrap();
        app.poll_vk();
        assert_eq!(app.status_msg.as_ref().unwrap().0, "Недоступен");
        assert_eq!(app.vk.visible_len(), 2);
        app.move_vk_selection(1);
        app.vk_activate_selected();
        assert!(matches!(
            rx.try_recv(),
            Ok(VkRequest::ResolveAudio { track, .. }) if track.audio_id == 2
        ));
    }

    #[test]
    fn stale_vk_replies_after_back_or_logout_are_ignored() {
        let (mut app, _, _) = App::for_test(Default::default());
        let (requests, _rx) = crossbeam_channel::unbounded();
        let (tx, responses) = crossbeam_channel::unbounded();
        app.vk_req_tx = requests;
        app.vk_res_rx = responses;
        app.vk.section = VkSection::Playlists;
        app.vk.open_playlist = Some(("Old".into(), vec![]));
        app.vk.playlist_tracks_req = Some(5);
        app.vk.playlist_tracks_busy = true;
        app.set_vk_section(VkSection::Playlists);
        tx.send(VkResponse::PlaylistTracks {
            req_id: 5,
            title: "Old".into(),
            result: Ok(Vec::new()),
        })
        .unwrap();
        app.poll_vk();
        assert!(app.vk.open_playlist.is_none());
        assert!(!app.vk.playlist_tracks_busy);

        app.vk.search.set("test");
        app.submit_vk_search();
        let req_id = app.vk.search_req.unwrap();
        assert!(app.vk.current_tracks().is_none());
        app.set_vk_section(VkSection::MyAudio);
        tx.send(VkResponse::Search {
            req_id,
            result: Err("old search".into()),
        })
        .unwrap();
        app.poll_vk();
        assert!(app.vk.error.is_none());
        app.request_vk_my_audio();
        let req_id = app.vk.my_req.unwrap();
        app.vk_logout();
        tx.send(VkResponse::MyAudio {
            req_id,
            result: Ok(Vec::new()),
        })
        .unwrap();
        app.poll_vk();
        assert!(!app.vk.my_loaded);
        assert!(!app.vk.my_busy);
    }
}
