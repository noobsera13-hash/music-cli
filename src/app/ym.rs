use super::App;
use crate::core::queue::{QueueSource, ym_track_id};
use crate::core::ym::model::{YmContinuation, YmPlaylist, YmTrackItem, YmView};
use crate::core::ym::worker::{
    LoginEvent, SearchRequest, SearchResponse, YmBackendRequest, YmBackendResponse,
};
use crate::ui::text_input::TextField;

pub struct LoginPrompt {
    pub user_code: String,
    pub verification_url: String,
}

/// Состояние вкладки «Яндекс Музыка».
///
/// Хранит все данные для трёх основных секций: поиск, моя волна, мои плейлисты и лайки.
#[derive(Default)]
pub struct YmState {
    // ---- поиск (существующий) ----
    pub search: TextField,
    pub results: Vec<YmTrackItem>,
    pub selected: usize,
    pub scroll: usize,
    pub busy: bool,
    pub error: Option<String>,
    pub generation: u64,
    pub login: Option<LoginPrompt>,
    pub login_pending: bool,

    // ---- навигация по вьюхам ----
    pub view: YmView,
    pub previous_view: YmView, // для Backspace

    // ---- мои плейлисты ----
    pub playlists: Vec<YmPlaylist>,
    pub playlist_selected: usize,
    pub playlist_scroll: usize,

    // ---- треки в открытом плейлисте ----
    pub playlist_tracks: Vec<YmTrackItem>,
    pub playlist_tracks_selected: usize,
    pub playlist_tracks_scroll: usize,

    // ---- лайки ----
    pub likes_tracks: Vec<YmTrackItem>,
    pub likes_selected: usize,
    pub likes_scroll: usize,

    // ---- волна ----
    pub wave_tracks: Vec<YmTrackItem>,
    pub wave_selected: usize,
    pub wave_scroll: usize,
    pub wave_loaded: bool, // первый раз загружено
    pub wave_waiting_at_eof: bool, // трек кончился, ждём следующую партию

    // ---- флаги ожидания бэкенда ----
    pub pending_backend: bool,
}

impl App {
    // =========================== ПОИСК ========================================

    pub(super) fn submit_ym_search(&mut self) {
        let query = self.ym.search.as_str().trim().to_string();
        if query.is_empty() {
            self.ym.results.clear();
            self.ym.selected = 0;
            self.ym.scroll = 0;
            self.ym.error = None;
            self.hitboxes.invalidate();
            return;
        }
        self.ym.generation = self.ym.generation.wrapping_add(1);
        self.ym.busy = true;
        self.ym.error = None;
        self.ym.selected = 0;
        self.ym.scroll = 0;
        // Поиск всегда показывает результаты — переключаемся на вьюху поиска.
        self.ym.view = YmView::Search;
        self.ym.previous_view = YmView::Search;
        if self
            .ym_search_tx
            .try_send(SearchRequest {
                generation: self.ym.generation,
                query,
            })
            .is_err()
        {
            self.ym.busy = false;
            self.ym.error = Some("Поиск занят. Повтори запрос".into());
        }
    }

    pub(super) fn handle_ym_search(&mut self, response: SearchResponse) {
        if response.generation != self.ym.generation {
            return;
        }
        self.ym.busy = false;
        match response.result {
            Ok(results) => {
                let count = results.len();
                self.ym.results = results;
                self.ym.selected = 0;
                self.ym.scroll = 0;
                self.ym.error = None;
                self.set_status(format!("Яндекс Музыка: найдено {count}"));
            }
            Err(message) => {
                self.ym.error = Some(message.clone());
                self.set_status(message);
            }
        }
        self.hitboxes.invalidate();
    }

    pub fn ym_move_selection(&mut self, delta: isize) {
        let count = match self.ym.view {
            YmView::Search => self.ym.results.len(),
            YmView::Playlists => self.ym.playlists.len(),
            YmView::PlaylistTracks => self.ym.playlist_tracks.len(),
            YmView::Likes => self.ym.likes_tracks.len(),
            YmView::Wave => self.ym.wave_tracks.len(),
        };
        if count == 0 {
            return;
        }
        self.search_focused = false;
        self.hitboxes.invalidate();
        use YmView::*;
        let max = count - 1;
        match self.ym.view {
            Search => {
                self.ym.selected = (self.ym.selected as isize + delta).clamp(0, max as isize) as usize;
            }
            Playlists => {
                self.ym.playlist_selected =
                    (self.ym.playlist_selected as isize + delta).clamp(0, max as isize) as usize;
            }
            PlaylistTracks => {
                self.ym.playlist_tracks_selected =
                    (self.ym.playlist_tracks_selected as isize + delta).clamp(0, max as isize) as usize;
            }
            Likes => {
                self.ym.likes_selected =
                    (self.ym.likes_selected as isize + delta).clamp(0, max as isize) as usize;
            }
            Wave => {
                self.ym.wave_selected =
                    (self.ym.wave_selected as isize + delta).clamp(0, max as isize) as usize;
            }
        }
    }

    /// Запустить текущий выбранный трек на текущей вьюхе.
    pub fn play_ym_current_view(&mut self) {
        let (tracks, selected) = match self.ym.view {
            YmView::Search => (&self.ym.results, self.ym.selected),
            YmView::PlaylistTracks => (&self.ym.playlist_tracks, self.ym.playlist_tracks_selected),
            YmView::Likes => (&self.ym.likes_tracks, self.ym.likes_selected),
            YmView::Wave => (&self.ym.wave_tracks, self.ym.wave_selected),
            YmView::Playlists => return, // плейлист не трек — Enter открывает его
        };
        if tracks.is_empty() {
            return;
        }
        let start = selected.min(tracks.len() - 1);
        let entries: Vec<_> = tracks
            .iter()
            .cloned()
            .map(|item| (ym_track_id(item.id), QueueSource::Ym(item)))
            .collect();
        let is_wave = self.ym.view == YmView::Wave;
        let continuation = is_wave.then(|| self.queue.ym_continuation.clone()).flatten();
        self.start_queue(entries, start, false, None, false);
        if is_wave {
            // start_queue заменяет очередь и обнуляет продолжение — возвращаем
            // batch-id, чтобы волна догружалась дальше.
            self.queue.ym_continuation = continuation;
            self.queue.is_mix = true;
            self.ym.wave_waiting_at_eof = false;
            self.set_status("Моя волна");
        }
        if self.config.ym_token.is_none() {
            self.set_status(
                "Без входа Яндекс играет 30-секундный фрагмент · L — войти в аккаунт",
            );
        }
    }

    // =========================== ВХОД =========================================

    pub fn ym_start_login(&mut self) {
        if self.ym.login_pending {
            return;
        }
        self.ym.error = None;
        if self.ym_login_tx.try_send(()).is_ok() {
            self.ym.login_pending = true;
            self.set_status("Запрашиваю код входа Яндекс Музыки…");
        } else {
            self.set_status("Вход уже запрошен. Подожди пару секунд");
        }
    }

    pub(super) fn handle_ym_login(&mut self, event: LoginEvent) {
        match event {
            LoginEvent::Code {
                user_code,
                verification_url,
            } => {
                self.set_status(format!(
                    "Открой {verification_url} и введи код {user_code}"
                ));
                self.ym.login = Some(LoginPrompt {
                    user_code,
                    verification_url,
                });
            }
            LoginEvent::Done(token) => {
                self.config.ym_token = Some(token);
                self.persist_config();
                self.ym.login = None;
                self.ym.login_pending = false;
                self.ym.error = None;
                self.set_status("Вход в Яндекс Музыку выполнен");
                if !self.ym.search.as_str().trim().is_empty() {
                    self.submit_ym_search();
                }
            }
            LoginEvent::Failed(message) => {
                self.ym.login = None;
                self.ym.login_pending = false;
                self.ym.error = Some(message.clone());
                self.set_status(message);
            }
        }
        self.hitboxes.invalidate();
    }

    // =========================== НАВИГАЦИЯ ====================================

    /// Переключить вьюху, запросив данные, если их ещё нет.
    pub fn ym_switch_view(&mut self, target: YmView) {
        if target == self.ym.view {
            return;
        }
        self.ym.previous_view = self.ym.view;
        self.ym.view = target;
        self.ym.error = None;
        self.search_focused = false;

        let token = self.config.ym_token.clone();
        if token.is_none() {
            self.set_status("Для этого раздела нужен вход. Нажми L");
            return;
        }

        use YmView::*;
        match target {
            Search => {} // поиск всегда готов
            Playlists if self.ym.playlists.is_empty() && !self.ym.pending_backend => {
                self.ym.pending_backend = true;
                let _ = self
                    .ym_backend_tx
                    .try_send(YmBackendRequest::FetchPlaylists(token.unwrap_or_default()));
                self.set_status("Загружаю плейлисты…");
            }
            Likes if self.ym.likes_tracks.is_empty() && !self.ym.pending_backend => {
                self.ym.pending_backend = true;
                let _ = self
                    .ym_backend_tx
                    .try_send(YmBackendRequest::FetchLikesTracks(token.unwrap_or_default()));
                self.set_status("Загружаю лайки…");
            }
            Wave if !self.ym.wave_loaded && !self.ym.pending_backend => {
                self.ym.pending_backend = true;
                let _ = self
                    .ym_backend_tx
                    .try_send(YmBackendRequest::FetchWaveTracks(None, token.unwrap_or_default()));
                self.set_status("Загружаю Мою волну…");
            }
            _ => {}
        }
        self.hitboxes.invalidate();
    }

    /// Вернуться к предыдущей вьюхе (Backspace).
    pub fn ym_back(&mut self) {
        let prev = self.ym.previous_view;
        self.ym.view = prev;
        self.ym.previous_view = YmView::Search; // по умолчанию
        self.search_focused = false;
        self.hitboxes.invalidate();
    }

    // =========================== ПЛЕЙЛИСТЫ ====================================

    /// Открыть плейлист по индексу в списке.
    pub fn ym_open_playlist(&mut self, index: usize) {
        let Some(pl) = self.ym.playlists.get(index) else {
            return;
        };
        let token = self.config.ym_token.clone().unwrap_or_default();
        self.ym.pending_backend = true;
        let _ = self
            .ym_backend_tx
            .try_send(YmBackendRequest::FetchPlaylistTracks(pl.kind, token));
        self.ym.previous_view = self.ym.view;
        self.ym.view = YmView::PlaylistTracks;
        self.ym.playlist_tracks_selected = 0;
        self.ym.playlist_tracks_scroll = 0;
        self.set_status(format!("Загружаю плейлист: {}…", pl.title));
        self.hitboxes.invalidate();
    }

    // ========================== ВОЛНА (МОЯ ВОЛНА) =============================

    /// Дозагрузить следующую партию волны.
    pub(super) fn prefetch_ym_wave(&mut self) {
        if self.queue.remaining() > 2 {
            return;
        }
        let Some(cont) = self.queue.ym_continuation.as_ref() else {
            return;
        };
        if self.ym.pending_backend {
            return;
        }
        let token = self.config.ym_token.clone().unwrap_or_default();
        self.ym.pending_backend = true;
        let _ = self
            .ym_backend_tx
            .try_send(YmBackendRequest::FetchWaveTracks(
                Some(cont.batch_id.clone()),
                token,
            ));
    }

    // =========================== БЭКЕНД ======================================

    /// Обработчик ответов от `spawn_backend`.
    pub(super) fn handle_ym_backend(&mut self, response: YmBackendResponse) {
        self.ym.pending_backend = false;
        match response {
            YmBackendResponse::Playlists(result) => match result {
                Ok(list) => {
                    self.ym.playlists = list;
                    self.ym.error = None;
                    self.set_status(format!(
                        "Плейлисты: {} шт.",
                        self.ym.playlists.len()
                    ));
                }
                Err(e) => {
                    self.ym.error = Some(e.clone());
                    self.set_status(e);
                }
            },
            YmBackendResponse::PlaylistTracks(result) => match result {
                Ok(tracks) => {
                    self.ym.playlist_tracks = tracks;
                    self.ym.error = None;
                    self.set_status(format!(
                        "Плейлист: {} треков",
                        self.ym.playlist_tracks.len()
                    ));
                }
                Err(e) => {
                    self.ym.error = Some(e.clone());
                    self.set_status(e);
                }
            },
            YmBackendResponse::LikesTracks(result) => match result {
                Ok(tracks) => {
                    self.ym.likes_tracks = tracks;
                    self.ym.error = None;
                    self.set_status(format!(
                        "Лайки: {} треков",
                        self.ym.likes_tracks.len()
                    ));
                }
                Err(e) => {
                    self.ym.error = Some(e.clone());
                    self.set_status(e);
                }
            },
            YmBackendResponse::WaveTracks(result) => {
                // Трек кончился, пока ждали эту партию — после append сразу
                // переходим к следующему (как у YouTube-микса).
                let waiting = std::mem::take(&mut self.ym.wave_waiting_at_eof);
                match result {
                    Ok((tracks, next_batch)) => {
                        self.ym.wave_loaded = true;
                        let had_tracks = !tracks.is_empty();
                        let playing = self.queue.is_mix && self.queue.current().is_some();
                        if had_tracks {
                            // Если волна уже играет, добавляем треки в очередь.
                            if playing && self.queue.ym_continuation.is_some() {
                                let entries: Vec<_> = tracks
                                    .iter()
                                    .cloned()
                                    .map(|item| (ym_track_id(item.id), QueueSource::Ym(item)))
                                    .collect();
                                self.queue.append(entries);
                                self.queue.revision += 1;
                                self.audio.set_queue_revision(self.queue.revision);
                            } else {
                                // Первая загрузка — сохраняем во wave_tracks.
                                // Не перезаписываем существующие треки, чтобы
                                // не сбросить выделение.
                                if self.ym.wave_tracks.is_empty() {
                                    self.ym.wave_tracks = tracks;
                                } else {
                                    self.ym.wave_tracks.extend(tracks);
                                }
                            }
                        }
                        if let Some(batch_id) = next_batch {
                            self.queue.ym_continuation = Some(YmContinuation { batch_id });
                        } else {
                            self.queue.ym_continuation = None;
                        }
                        self.ym.error = None;
                        if waiting {
                            // Трек уже кончился: либо стартуем следующий,
                            // либо честно завершаем волну, если партия пустая.
                            if had_tracks {
                                self.handle_track_ended();
                            } else {
                                self.queue.is_mix = false;
                                self.set_status("Моя волна закончилась");
                            }
                        } else if playing {
                            // Фоновая догрузка — не перебиваем статус трека,
                            // но заранее резолвим следующий.
                            self.prime_next_track();
                        } else {
                            self.set_status(format!(
                                "Моя волна: {} треков",
                                self.ym.wave_tracks.len()
                            ));
                        }
                    }
                    Err(e) => {
                        self.ym.error = Some(e.clone());
                        self.set_status(e);
                        if waiting {
                            // Догрузить не вышло — не оставляем зависшую волну.
                            self.queue.ym_continuation = None;
                            self.queue.is_mix = false;
                        }
                    }
                }
            }
        }
        // Если трек кончился, а догрузку волны заблокировал другой запрос
        // (общий флаг pending_backend) — пробуем ещё раз теперь, когда он свободен.
        if self.ym.wave_waiting_at_eof
            && self.queue.is_mix
            && self.queue.ym_continuation.is_some()
        {
            self.prefetch_ym_wave();
        }
        self.hitboxes.invalidate();
    }
}