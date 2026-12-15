use super::App;
use crate::core::queue::QueueSource;
use crate::core::spotify::{
    SpCollection, SpPage, SpRequest, SpResponse, SpSection, SpStatus, SpTrack,
};
use crate::core::types::SourceTab;
use crate::ui::text_input::TextField;

#[derive(Default)]
pub struct SpotifyState {
    pub section: SpSection,
    pub status: SpStatus,
    pub page: SpPage,
    pub stack: Vec<(SpPage, usize)>,
    pub search: TextField,
    pub selected: usize,
    pub scroll: usize,
    pub busy: bool,
    pub error: Option<String>,
    pub(super) initialized: bool,
}

impl SpotifyState {
    pub fn visible_len(&self) -> usize {
        self.page.collections.len() + self.page.tracks.len()
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.status, SpStatus::Ready { .. })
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

    pub fn selected_track(&self) -> Option<&SpTrack> {
        let offset = self.page.collections.len();
        self.selected
            .checked_sub(offset)
            .and_then(|idx| self.page.tracks.get(idx))
    }

    pub fn selected_collection(&self) -> Option<&SpCollection> {
        self.page.collections.get(self.selected)
    }
}

impl App {
    pub(super) fn init_spotify_tab(&mut self) {
        if !self.spotify.initialized {
            self.spotify.initialized = true;
            self.spotify.status = SpStatus::Connecting;
            self.spotify.busy = true;
            let _ = self.spotify_req_tx.send(SpRequest::Restore);
        }
    }

    pub fn set_spotify_section(&mut self, section: SpSection) {
        self.spotify.section = section;
        self.spotify.stack.clear();
        self.spotify.selected = 0;
        self.spotify.scroll = 0;
        self.spotify.error = None;
        if !self.spotify.is_ready() {
            return;
        }
        match section {
            SpSection::Liked => self.request_spotify(SpRequest::Liked),
            SpSection::Playlists => self.request_spotify(SpRequest::Playlists),
            SpSection::Albums => self.request_spotify(SpRequest::Albums),
            SpSection::Search => {
                if !self.spotify.search.as_str().trim().is_empty() {
                    self.submit_spotify_search();
                }
            }
        }
    }

    pub fn spotify_login_or_logout(&mut self) {
        self.spotify.error = None;
        if self.spotify.is_ready() {
            self.spotify.busy = true;
            self.spotify.page = SpPage::default();
            self.spotify.stack.clear();
            let _ = self.spotify_req_tx.send(SpRequest::Logout);
            self.set_status("Выход из Spotify…");
        } else {
            self.spotify.status = SpStatus::WaitingBrowser;
            self.spotify.busy = true;
            let _ = self.spotify_req_tx.send(SpRequest::Login);
            self.set_status("Открыт вход в Spotify в браузере…");
        }
    }

    pub fn submit_spotify_search(&mut self) {
        let query = self.spotify.search.as_str().trim().to_string();
        if query.is_empty() {
            return;
        }
        self.spotify.section = SpSection::Search;
        self.spotify.stack.clear();
        self.spotify.selected = 0;
        self.spotify.scroll = 0;
        self.spotify.error = None;
        self.request_spotify(SpRequest::Search(query));
    }

    pub fn spotify_refresh(&mut self) {
        if !self.spotify.is_ready() {
            self.spotify.initialized = false;
            self.init_spotify_tab();
            return;
        }
        let sec = self.spotify.section;
        self.set_spotify_section(sec);
    }

    pub fn spotify_back(&mut self) -> bool {
        if let Some((prev_page, prev_sel)) = self.spotify.stack.pop() {
            self.spotify.page = prev_page;
            self.spotify.selected = prev_sel;
            self.spotify.scroll = 0;
            self.spotify.clamp_selection();
            return true;
        }
        false
    }

    pub fn spotify_activate_selected(&mut self) {
        if !self.spotify.is_ready() {
            self.spotify_login_or_logout();
            return;
        }
        if let Some(col) = self.spotify.selected_collection().cloned() {
            let prev = (self.spotify.page.clone(), self.spotify.selected);
            self.spotify.stack.push(prev);
            self.spotify.selected = 0;
            self.spotify.scroll = 0;
            self.request_spotify(SpRequest::Open(col));
            return;
        }
        let offset = self.spotify.page.collections.len();
        let Some(track_idx) = self.spotify.selected.checked_sub(offset) else {
            return;
        };
        if track_idx >= self.spotify.page.tracks.len() {
            return;
        }
        let entries: Vec<_> = self
            .spotify
            .page
            .tracks
            .iter()
            .cloned()
            .map(|t| (t.track_id(), QueueSource::Spotify(t)))
            .collect();
        self.start_queue(entries, track_idx, true, None, false);
    }

    pub fn move_spotify_selection(&mut self, delta: isize) {
        let len = self.spotify.visible_len();
        if len == 0 {
            self.spotify.selected = 0;
            return;
        }
        let next = (self.spotify.selected as isize + delta).clamp(0, (len - 1) as isize) as usize;
        self.spotify.selected = next;
    }

    pub fn poll_spotify(&mut self) -> bool {
        let mut changed = false;
        while let Ok(resp) = self.spotify_res_rx.try_recv() {
            changed = true;
            match resp {
                SpResponse::Status(status) => {
                    let became_ready =
                        !self.spotify.is_ready() && matches!(status, SpStatus::Ready { .. });
                    self.spotify.status = status.clone();
                    self.spotify.busy =
                        matches!(status, SpStatus::Connecting | SpStatus::WaitingBrowser);
                    if became_ready {
                        self.spotify.error = None;
                        self.set_status("Spotify подключён");
                        if self.spotify.page.tracks.is_empty()
                            && self.spotify.page.collections.is_empty()
                        {
                            self.request_spotify(SpRequest::Liked);
                        }
                    } else if matches!(status, SpStatus::LoggedOut) {
                        self.spotify.page = SpPage::default();
                        self.spotify.stack.clear();
                    }
                }
                SpResponse::Page(page) => {
                    self.spotify.busy = false;
                    self.spotify.error = None;
                    self.spotify.page = page;
                    self.spotify.selected = 0;
                    self.spotify.scroll = 0;
                }
                SpResponse::Error(msg) => {
                    self.spotify.busy = false;
                    self.spotify.error = Some(msg.clone());
                    if self.active_tab == SourceTab::Spotify {
                        self.set_status(&msg);
                    }
                }
            }
        }
        changed
    }

    fn request_spotify(&mut self, req: SpRequest) {
        self.spotify.busy = true;
        self.spotify.error = None;
        let _ = self.spotify_req_tx.send(req);
    }
}
