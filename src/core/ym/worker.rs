use super::api::{self, ResolvedYm};
use super::model::YmTrackItem;
use crate::core::queue::ResolveKey;
use crate::core::stream::youtube::ResolvedSource;
use crate::core::types::{TrackSource, YtTrackItem};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::time::{Duration, Instant};

pub struct SearchRequest {
    pub generation: u64,
    pub query: String,
}

pub struct SearchResponse {
    pub generation: u64,
    pub result: Result<Vec<YmTrackItem>, String>,
}

pub fn spawn_search() -> (Sender<SearchRequest>, Receiver<SearchResponse>) {
    let (tx, requests) = bounded::<SearchRequest>(8);
    let (responses, rx) = bounded::<SearchResponse>(8);
    std::thread::Builder::new()
        .name("ym-search".into())
        .spawn(move || {
            let agent = api::agent();
            while let Ok(request) = requests.recv() {
                let result = api::search(&agent, &request.query);
                if responses
                    .send(SearchResponse {
                        generation: request.generation,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .expect("спавн ym-search");
    (tx, rx)
}

/// Запрос на резолв аудио-ссылки для Ym-трека.
pub struct YmResolveRequest {
    pub key: ResolveKey,
    pub item: YmTrackItem,
    pub token: Option<String>,
}

/// Ответ резолва — построенный `ResolvedSource`.
pub struct YmResolveResponse {
    pub key: ResolveKey,
    pub result: Result<ResolvedSource, String>,
}

/// Превращает `ResolvedYm` в `ResolvedSource`, нужный `Transport::open_resolved`.
fn to_resolved_source(item: &YmTrackItem, resolved: ResolvedYm) -> ResolvedSource {
    ResolvedSource {
        item: YtTrackItem {
            id: item.id.to_string(),
            webpage_url: item.web_url(),
            title: item.title.clone(),
            artist: item.artist.clone(),
            duration_ms: item.duration_ms,
            thumbnail: item.thumbnail.clone(),
        },
        source: TrackSource::HttpVod {
            url: resolved.url,
            ext: resolved.ext,
            headers: vec![],
            cover_url: item.thumbnail.clone(),
        },
        duration_ms: item.duration_ms,
        album: "Яндекс Музыка".to_string(),
    }
}

/// Если токен есть — треки полные, иначе 30-сек preview.
pub fn spawn_resolver(name: &str) -> (Sender<YmResolveRequest>, Receiver<YmResolveResponse>) {
    let (tx, requests) = bounded::<YmResolveRequest>(32);
    let (responses, rx) = bounded::<YmResolveResponse>(32);
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let agent = api::agent();
            while let Ok(request) = requests.recv() {
                let result = api::resolve(&agent, &request.item, request.token.as_deref());
                let response = match result {
                    Ok(resolved) => Ok(to_resolved_source(&request.item, resolved)),
                    Err(err) => Err(err),
                };
                if responses
                    .send(YmResolveResponse {
                        key: request.key,
                        result: response,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .expect("спавн ym-resolver");
    (tx, rx)
}

// ----- Вход через Device Flow ------------------------------------------------

/// Событие логина.
pub enum LoginEvent {
    Code {
        user_code: String,
        verification_url: String,
    },
    Done(String),
    Failed(String),
}

/// Воркер входа: запрашивает код и опрашивает токен.
pub fn spawn_login() -> (Sender<()>, Receiver<LoginEvent>) {
    let (tx, requests) = bounded::<()>(4);
    let (events, rx) = bounded::<LoginEvent>(4);
    std::thread::Builder::new()
        .name("ym-login".into())
        .spawn(move || {
            let agent = api::agent();
            while let Ok(()) = requests.recv() {
                let device_code = match api::request_device_code(&agent) {
                    Ok(code) => code,
                    Err(e) => {
                        let _ = events.send(LoginEvent::Failed(e));
                        continue;
                    }
                };
                if events
                    .send(LoginEvent::Code {
                        user_code: device_code.user_code,
                        verification_url: device_code.verification_url,
                    })
                    .is_err()
                {
                    break;
                }
                let interval = Duration::from_secs(device_code.interval.max(5));
                let deadline = Instant::now() + Duration::from_secs(device_code.expires_in);
                loop {
                    std::thread::sleep(interval);
                    if Instant::now() > deadline {
                        let _ = events.send(LoginEvent::Failed("Код входа истёк".into()));
                        break;
                    }
                    match api::poll_token(&agent, &device_code.device_code) {
                        Ok(api::TokenPoll::Token(token)) => {
                            if events.send(LoginEvent::Done(token)).is_err() {
                                return;
                            }
                            break;
                        }
                        Ok(api::TokenPoll::Pending) => {}
                        Err(e) => {
                            let _ = events.send(LoginEvent::Failed(e));
                            break;
                        }
                    }
                }
            }
        })
        .expect("спавн ym-login");
    (tx, rx)
}

// ----- Бэкенд: волна, плейлисты, лайки --------------------------------------

use super::model::YmPlaylist;

/// Запрос к бэкенду Яндекс Музыки.
#[derive(Debug)]
pub enum YmBackendRequest {
    FetchPlaylists(String),        // token (uid запросится лениво)
    FetchPlaylistTracks(u32, String), // kind, token
    FetchLikesTracks(String),      // token
    FetchWaveTracks(Option<String>, String), // batch-id, token
}

/// Ответ от бэкенда.
#[derive(Debug)]
pub enum YmBackendResponse {
    Playlists(Result<Vec<YmPlaylist>, String>),
    PlaylistTracks(Result<Vec<YmTrackItem>, String>),
    LikesTracks(Result<Vec<YmTrackItem>, String>),
    WaveTracks(Result<(Vec<YmTrackItem>, Option<String>), String>),
}

/// Кеширует uid между запросами.
pub fn spawn_backend() -> (Sender<YmBackendRequest>, Receiver<YmBackendResponse>) {
    let (tx, requests) = bounded::<YmBackendRequest>(8);
    let (responses, rx) = bounded::<YmBackendResponse>(8);
    std::thread::Builder::new()
        .name("ym-backend".into())
        .spawn(move || {
            let agent = api::agent();
            let mut uid: Option<u64> = None;

            while let Ok(req) = requests.recv() {
                use YmBackendRequest::*;
                use YmBackendResponse as Resp;

                let resp = match req {
                    FetchPlaylists(token) => {
                        if uid.is_none() {
                            uid = api::fetch_uid(&agent, &token).ok();
                        }
                        match uid {
                            Some(u) => Resp::Playlists(api::fetch_playlists(&agent, u, &token)),
                            None => Resp::Playlists(Err("Не удалось получить uid".into())),
                        }
                    }
                    FetchPlaylistTracks(kind, token) => {
                        if uid.is_none() {
                            uid = api::fetch_uid(&agent, &token).ok();
                        }
                        match uid {
                            Some(u) => Resp::PlaylistTracks(api::fetch_playlist_tracks(&agent, u, kind, &token)),
                            None => Resp::PlaylistTracks(Err("Не удалось получить uid".into())),
                        }
                    }
                    FetchLikesTracks(token) => {
                        if uid.is_none() {
                            uid = api::fetch_uid(&agent, &token).ok();
                        }
                        match uid {
                            Some(u) => Resp::LikesTracks(api::fetch_likes_tracks(&agent, u, &token)),
                            None => Resp::LikesTracks(Err("Не удалось получить uid".into())),
                        }
                    }
                    FetchWaveTracks(batch_id, token) => {
                        Resp::WaveTracks(api::fetch_wave_tracks(
                            &agent,
                            "user:onyourwave",
                            batch_id.as_deref(),
                            &token,
                        ))
                    }
                };
                if responses.send(resp).is_err() {
                    break;
                }
            }
        })
        .expect("спавн ym-backend");
    (tx, rx)
}