//! Spotify (Premium) streaming source (adapted from `pacchetto/music-cli-lite`, MIT).
//!
//! `librespot` fetches and decrypts the Ogg Vorbis stream; decoding, resampling, EQ,
//! speed, normalization, output, seeking, and visualizers run in our own Symphonia pipeline.
//! Web API refresh tokens are encrypted via `SpotifySecretStore` (DPAPI on Windows, 0600 on Unix).

pub mod secrets;

use crate::core::types::{TrackId, TrackMeta, TrackSource};
use crossbeam_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use symphonia::core::io::MediaSource;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SpSection {
    #[default]
    Liked,
    Playlists,
    Albums,
    Search,
}

impl SpSection {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Liked => "Любимые",
            Self::Playlists => "Плейлисты",
            Self::Albums => "Альбомы",
            Self::Search => "Поиск",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpTrack {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub cover_url: Option<String>,
}

impl SpTrack {
    pub fn track_id(&self) -> TrackId {
        spotify_track_id(&self.uri)
    }

    pub fn to_track_meta(&self) -> TrackMeta {
        let title = if self.title.trim().is_empty() {
            "Без названия".to_string()
        } else {
            self.title.clone()
        };
        let artist = if self.artist.trim().is_empty() {
            "Неизвестный исполнитель".to_string()
        } else {
            self.artist.clone()
        };
        let search_haystack = format!("{} {} {}", artist, title, self.album).to_lowercase();
        TrackMeta {
            id: self.track_id(),
            source: TrackSource::Spotify {
                uri: self.uri.clone(),
                cover_url: self.cover_url.clone(),
            },
            file_name: self.uri.clone(),
            title,
            artist,
            album: if self.album.is_empty() {
                "Spotify".into()
            } else {
                self.album.clone()
            },
            year: None,
            album_artist: None,
            track_number: None,
            disc_number: None,
            duration_ms: (self.duration_ms > 0).then_some(self.duration_ms),
            container: "OGG".into(),
            codec: "VORBIS".into(),
            sample_rate: Some(44_100),
            channels: Some(2),
            bit_depth: None,
            bitrate_kbps: Some(320),
            file_size: 0,
            mtime_secs: 0,
            first_seen_secs: 0,
            search_haystack,
        }
    }
}

pub fn spotify_track_id(uri: &str) -> TrackId {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("spotify", uri).hash(&mut hasher);
    hasher.finish()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpKind {
    Playlist,
    Album,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpCollection {
    pub kind: SpKind,
    pub id: String,
    pub name: String,
    pub by: String,
    pub total: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpPage {
    pub title: String,
    pub collections: Vec<SpCollection>,
    pub tracks: Vec<SpTrack>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SpStatus {
    #[default]
    Unknown,
    LoggedOut,
    Connecting,
    WaitingBrowser,
    Ready {
        user: String,
    },
    #[cfg_attr(feature = "spotify", allow(dead_code))]
    Unavailable(String),
}

#[derive(Debug)]
pub enum SpRequest {
    Restore,
    Login,
    Logout,
    Liked,
    Playlists,
    Albums,
    Open(SpCollection),
    Search(String),
}

#[derive(Debug)]
pub enum SpResponse {
    Status(SpStatus),
    Page(SpPage),
    Error(String),
}

pub fn spawn_worker() -> (Sender<SpRequest>, Receiver<SpResponse>) {
    let (req_tx, req_rx) = crossbeam_channel::bounded::<SpRequest>(16);
    let (res_tx, res_rx) = crossbeam_channel::bounded::<SpResponse>(16);
    std::thread::Builder::new()
        .name("spotify".into())
        .stack_size(1024 * 1024)
        .spawn(move || {
            for req in req_rx {
                for res in backend::handle(req) {
                    if res_tx.send(res).is_err() {
                        return;
                    }
                }
            }
        })
        .ok();
    (req_tx, res_rx)
}

pub fn open_media_source(uri: &str) -> Result<Box<dyn MediaSource>, String> {
    backend::open_media_source(uri)
}

#[cfg(not(feature = "spotify"))]
mod backend {
    use super::*;

    const OFF: &str = "Сборка без Spotify (feature `spotify` выключена)";

    pub fn handle(_: SpRequest) -> Vec<SpResponse> {
        vec![SpResponse::Status(SpStatus::Unavailable(OFF.into()))]
    }

    pub fn open_media_source(_: &str) -> Result<Box<dyn MediaSource>, String> {
        Err(OFF.into())
    }
}

#[cfg(feature = "spotify")]
mod backend {
    use super::secrets::{SpotifySecretStore, StoredSpotifyToken};
    use super::*;
    use crate::config::app_data_dir;
    use crate::core::diagnostics::redact;
    use librespot_audio::{AudioDecrypt, AudioFile};
    use librespot_core::authentication::Credentials;
    use librespot_core::cache::Cache;
    use librespot_core::{Session, SessionConfig, SpotifyId, SpotifyUri};
    use librespot_metadata::audio::{AudioFileFormat, AudioItem};
    use serde_json::Value;
    use std::io::{self, Read, Seek, SeekFrom};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use url::Url;

    const DEFAULT_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
    const REDIRECT: &str = "http://127.0.0.1:8898/login";
    const SCOPES: &[&str] = &[
        "streaming",
        "user-read-private",
        "user-library-read",
        "playlist-read-private",
        "playlist-read-collaborative",
    ];
    const OGG_HEADER_END: u64 = 0xa7;
    const API: &str = "https://api.spotify.com/v1";

    struct Backend {
        rt: tokio::runtime::Runtime,
        session: Session,
        user: String,
    }

    struct WebToken {
        access: String,
        refresh: String,
        expires: Instant,
    }

    static BACKEND: Mutex<Option<Backend>> = Mutex::new(None);
    static WEB: Mutex<Option<WebToken>> = Mutex::new(None);

    fn dir() -> PathBuf {
        app_data_dir().join("spotify")
    }

    fn secret_store() -> SpotifySecretStore {
        SpotifySecretStore::new(&app_data_dir())
    }

    fn cache() -> Result<Cache, String> {
        Cache::new(Some(dir()), None, None, None).map_err(|e| format!("Кэш Spotify: {e}"))
    }

    pub fn handle(req: SpRequest) -> Vec<SpResponse> {
        let result = match req {
            SpRequest::Restore => return restore(),
            SpRequest::Login => return login(),
            SpRequest::Logout => return logout(),
            SpRequest::Liked => liked().map(|tracks| SpPage {
                title: "Любимые треки".into(),
                tracks,
                ..SpPage::default()
            }),
            SpRequest::Playlists => playlists().map(|collections| SpPage {
                title: "Мои плейлисты".into(),
                collections,
                ..SpPage::default()
            }),
            SpRequest::Albums => saved_albums().map(|collections| SpPage {
                title: "Мои альбомы".into(),
                collections,
                ..SpPage::default()
            }),
            SpRequest::Open(c) => match c.kind {
                SpKind::Playlist => playlist(&c.id),
                SpKind::Album => album(&c.id),
            }
            .map(|tracks| SpPage {
                title: c.name,
                tracks,
                ..SpPage::default()
            }),
            SpRequest::Search(q) => search(&q).map(|(collections, tracks)| SpPage {
                title: format!("Поиск: {q}"),
                collections,
                tracks,
            }),
        }
        .map(SpResponse::Page);
        vec![result.unwrap_or_else(SpResponse::Error)]
    }

    fn start_session(credentials: Credentials) -> Result<String, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_stack_size(1024 * 1024)
            .thread_name("spotify-rt")
            .enable_all()
            .build()
            .map_err(|e| format!("tokio: {e}"))?;
        let session = rt.block_on(async {
            let session = Session::new(SessionConfig::default(), Some(cache()?));
            session.connect(credentials, true).await.map_err(|e| {
                format!(
                    "Не удалось подключиться к Spotify: {}",
                    redact(&e.to_string())
                )
            })?;
            Ok::<_, String>(session)
        })?;
        let user = session.username();
        if let Some(old) = BACKEND.lock().unwrap().replace(Backend {
            rt,
            session,
            user: user.clone(),
        }) {
            old.session.shutdown();
            old.rt.shutdown_background();
        }
        Ok(user)
    }

    fn session() -> Result<(Session, tokio::runtime::Handle), String> {
        {
            let guard = BACKEND.lock().unwrap();
            if let Some(b) = guard.as_ref()
                && !b.session.is_invalid()
            {
                return Ok((b.session.clone(), b.rt.handle().clone()));
            }
        }
        let creds = cache()?
            .credentials()
            .ok_or_else(|| "Spotify: нужно войти (L во вкладке 6)".to_string())?;
        start_session(creds)?;
        let guard = BACKEND.lock().unwrap();
        let b = guard.as_ref().ok_or("Spotify: сессия не создана")?;
        Ok((b.session.clone(), b.rt.handle().clone()))
    }

    fn restore() -> Vec<SpResponse> {
        if let Some(b) = BACKEND.lock().unwrap().as_ref()
            && !b.session.is_invalid()
        {
            return vec![SpResponse::Status(SpStatus::Ready {
                user: b.user.clone(),
            })];
        }
        let has_creds = cache().ok().and_then(|c| c.credentials()).is_some();
        let refresh = secret_store()
            .load()
            .ok()
            .flatten()
            .map(|s| s.refresh_token);
        let (true, Some(refresh)) = (has_creds, refresh) else {
            return vec![SpResponse::Status(SpStatus::LoggedOut)];
        };
        let mut out = vec![SpResponse::Status(SpStatus::Connecting)];
        if let Err(e) = refresh_web_token(refresh.trim()) {
            out.push(SpResponse::Status(SpStatus::LoggedOut));
            out.push(SpResponse::Error(e));
            return out;
        }
        match session() {
            Ok(_) => {
                let user = display_name().unwrap_or_else(|_| current_user());
                out.push(SpResponse::Status(SpStatus::Ready { user }));
            }
            Err(e) => {
                out.push(SpResponse::Status(SpStatus::LoggedOut));
                out.push(SpResponse::Error(e));
            }
        }
        out
    }

    fn login() -> Vec<SpResponse> {
        let client = match librespot_oauth::OAuthClientBuilder::new(
            DEFAULT_CLIENT_ID,
            REDIRECT,
            SCOPES.to_vec(),
        )
        .open_in_browser()
        .with_custom_message("music-cli: вход в Spotify выполнен, вернись в терминал.")
        .build()
        {
            Ok(c) => c,
            Err(e) => return vec![SpResponse::Error(format!("Spotify OAuth: {e}"))],
        };
        let token = match client.get_access_token() {
            Ok(t) => t,
            Err(e) => {
                return vec![
                    SpResponse::Status(SpStatus::LoggedOut),
                    SpResponse::Error(format!(
                        "Вход в Spotify не удался: {}",
                        redact(&e.to_string())
                    )),
                ];
            }
        };
        store_web_token(&token.access_token, &token.refresh_token, token.expires_at);
        match start_session(Credentials::with_access_token(token.access_token)) {
            Ok(_) => {
                let user = display_name().unwrap_or_else(|_| current_user());
                vec![SpResponse::Status(SpStatus::Ready { user })]
            }
            Err(e) => vec![
                SpResponse::Status(SpStatus::LoggedOut),
                SpResponse::Error(e),
            ],
        }
    }

    fn logout() -> Vec<SpResponse> {
        if let Some(b) = BACKEND.lock().unwrap().take() {
            b.session.shutdown();
            b.rt.shutdown_background();
        }
        *WEB.lock().unwrap() = None;
        let _ = secret_store().clear();
        let _ = std::fs::remove_file(dir().join("credentials.json"));
        vec![SpResponse::Status(SpStatus::LoggedOut)]
    }

    fn current_user() -> String {
        BACKEND
            .lock()
            .unwrap()
            .as_ref()
            .map(|b| b.user.clone())
            .unwrap_or_default()
    }

    fn store_web_token(access: &str, refresh: &str, expires: Instant) {
        if !refresh.is_empty() {
            let _ = secret_store().save(&StoredSpotifyToken {
                refresh_token: refresh.to_string(),
            });
        }
        *WEB.lock().unwrap() = Some(WebToken {
            access: access.to_string(),
            refresh: refresh.to_string(),
            expires,
        });
    }

    fn refresh_web_token(refresh: &str) -> Result<(), String> {
        let client =
            librespot_oauth::OAuthClientBuilder::new(DEFAULT_CLIENT_ID, REDIRECT, SCOPES.to_vec())
                .build()
                .map_err(|e| format!("Spotify OAuth: {e}"))?;
        let token = client.refresh_token(refresh).map_err(|e| {
            format!(
                "Сессия Spotify истекла, войди снова (L): {}",
                redact(&e.to_string())
            )
        })?;
        let new_refresh = if token.refresh_token.is_empty() {
            refresh.to_string()
        } else {
            token.refresh_token
        };
        store_web_token(&token.access_token, &new_refresh, token.expires_at);
        Ok(())
    }

    fn access_token() -> Result<String, String> {
        let (access, refresh, expired) = {
            let guard = WEB.lock().unwrap();
            let t = guard
                .as_ref()
                .ok_or("Spotify: нужно войти (L во вкладке 6)")?;
            (
                t.access.clone(),
                t.refresh.clone(),
                Instant::now() + Duration::from_secs(60) >= t.expires,
            )
        };
        if !expired {
            return Ok(access);
        }
        refresh_web_token(&refresh)?;
        Ok(WEB.lock().unwrap().as_ref().unwrap().access.clone())
    }

    fn get(path: &str) -> Result<Value, String> {
        let url = if path.starts_with("https://") {
            let parsed =
                Url::parse(path).map_err(|_| "Spotify API: некорректный URL".to_string())?;
            if parsed.scheme() != "https" || parsed.host_str() != Some("api.spotify.com") {
                return Err("Spotify API: неразрешённый хост пагинации".into());
            }
            path.to_string()
        } else {
            format!("{API}{path}")
        };
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .middleware(crate::core::proxy::route)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .new_agent();
        let mut resp = agent
            .get(&url)
            .header("Authorization", &format!("Bearer {}", access_token()?))
            .call()
            .map_err(|e| format!("Spotify API: {}", redact(&e.to_string())))?;
        resp.body_mut()
            .read_json::<Value>()
            .map_err(|e| format!("Spotify API: {}", redact(&e.to_string())))
    }

    fn display_name() -> Result<String, String> {
        let me = get("/me")?;
        Ok(me["display_name"]
            .as_str()
            .or(me["id"].as_str())
            .unwrap_or_default()
            .to_string())
    }

    pub(super) fn parse_track(t: &Value, album_override: Option<&Value>) -> Option<SpTrack> {
        let uri = t["uri"].as_str()?;
        if !uri.starts_with("spotify:track:") || t["is_local"].as_bool() == Some(true) {
            return None;
        }
        let album = album_override.unwrap_or(&t["album"]);
        let cover_url = album["images"].as_array().and_then(|imgs| {
            imgs.iter()
                .filter(|i| i["width"].as_u64().unwrap_or(0) >= 300)
                .min_by_key(|i| i["width"].as_u64().unwrap_or(u64::MAX))
                .or_else(|| imgs.first())
                .and_then(|i| i["url"].as_str())
                .map(str::to_string)
        });
        Some(SpTrack {
            uri: uri.to_string(),
            title: t["name"].as_str().unwrap_or("?").to_string(),
            artist: names(&t["artists"]),
            album: album["name"].as_str().unwrap_or_default().to_string(),
            duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
            cover_url,
        })
    }

    fn names(artists: &Value) -> String {
        artists
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["name"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    }

    pub(super) fn parse_playlist(p: &Value) -> Option<SpCollection> {
        Some(SpCollection {
            kind: SpKind::Playlist,
            id: p["id"].as_str()?.to_string(),
            name: p["name"].as_str()?.to_string(),
            by: p["owner"]["display_name"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            total: p["tracks"]["total"].as_u64().unwrap_or(0) as u32,
        })
    }

    fn parse_album(a: &Value) -> Option<SpCollection> {
        Some(SpCollection {
            kind: SpKind::Album,
            id: a["id"].as_str()?.to_string(),
            name: a["name"].as_str()?.to_string(),
            by: names(&a["artists"]),
            total: a["total_tracks"].as_u64().unwrap_or(0) as u32,
        })
    }

    fn paged<T>(
        first: &str,
        max: usize,
        mut parse: impl FnMut(&Value) -> Option<T>,
    ) -> Result<Vec<T>, String> {
        let mut out = Vec::new();
        let mut url = Some(first.to_string());
        while let Some(u) = url.take() {
            let page = get(&u)?;
            let page = if page["items"].is_null() && page["tracks"].is_object() {
                &page["tracks"]
            } else {
                &page
            };
            if let Some(items) = page["items"].as_array() {
                out.extend(items.iter().filter_map(&mut parse));
            }
            if out.len() < max {
                url = page["next"].as_str().map(str::to_string);
            }
        }
        out.truncate(max);
        Ok(out)
    }

    pub(super) fn safe_id(id: &str) -> String {
        id.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
    }

    fn liked() -> Result<Vec<SpTrack>, String> {
        paged("/me/tracks?limit=50", 500, |i| {
            parse_track(&i["track"], None)
        })
    }

    fn playlist(id: &str) -> Result<Vec<SpTrack>, String> {
        let id = safe_id(id);
        paged(&format!("/playlists/{id}/tracks?limit=100"), 1000, |i| {
            parse_track(&i["track"], None)
        })
    }

    fn album(id: &str) -> Result<Vec<SpTrack>, String> {
        let id = safe_id(id);
        let info = get(&format!("/albums/{id}"))?;
        let header = serde_json::json!({ "name": info["name"], "images": info["images"] });
        paged(&format!("/albums/{id}/tracks?limit=50"), 500, |t| {
            parse_track(t, Some(&header))
        })
    }

    fn playlists() -> Result<Vec<SpCollection>, String> {
        paged("/me/playlists?limit=50", 500, parse_playlist)
    }

    fn saved_albums() -> Result<Vec<SpCollection>, String> {
        paged("/me/albums?limit=50", 500, |i| parse_album(&i["album"]))
    }

    fn search(q: &str) -> Result<(Vec<SpCollection>, Vec<SpTrack>), String> {
        let q: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
        let res = get(&format!("/search?type=track,album,playlist&limit=20&q={q}"))?;
        let list = |key: &str| res[key]["items"].as_array().cloned().unwrap_or_default();
        let mut collections: Vec<SpCollection> = list("albums")
            .iter()
            .filter_map(parse_album)
            .take(6)
            .collect();
        collections.extend(list("playlists").iter().filter_map(parse_playlist).take(6));
        let tracks = list("tracks")
            .iter()
            .filter_map(|t| parse_track(t, None))
            .collect();
        Ok((collections, tracks))
    }

    struct SpotifyMedia {
        inner: Mutex<AudioDecrypt<AudioFile>>,
        len: u64,
        pos: u64,
    }

    impl Read for SpotifyMedia {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.get_mut().unwrap().read(buf)?;
            self.pos += n as u64;
            Ok(n)
        }
    }

    impl Seek for SpotifyMedia {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            let target = match pos {
                SeekFrom::Start(p) => p as i64,
                SeekFrom::Current(d) => self.pos as i64 + d,
                SeekFrom::End(d) => self.len as i64 + d,
            };
            if target < 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "seek before start",
                ));
            }
            self.inner
                .get_mut()
                .unwrap()
                .seek(SeekFrom::Start(target as u64 + OGG_HEADER_END))?;
            self.pos = target as u64;
            Ok(self.pos)
        }
    }

    impl MediaSource for SpotifyMedia {
        fn is_seekable(&self) -> bool {
            true
        }
        fn byte_len(&self) -> Option<u64> {
            Some(self.len)
        }
    }

    pub fn open_media_source(uri: &str) -> Result<Box<dyn MediaSource>, String> {
        let (session, handle) = session()?;
        let spotify_uri = SpotifyUri::from_uri(uri).map_err(|e| format!("{uri}: {e}"))?;
        let track_id = SpotifyId::try_from(&spotify_uri).map_err(|e| format!("{uri}: {e}"))?;
        handle.block_on(async move {
            let item = AudioItem::get_file(&session, spotify_uri)
                .await
                .map_err(|e| format!("Spotify: трек недоступен: {e}"))?;
            let (file_id, kbps) = [
                (AudioFileFormat::OGG_VORBIS_320, 320),
                (AudioFileFormat::OGG_VORBIS_160, 160),
                (AudioFileFormat::OGG_VORBIS_96, 96),
            ]
            .into_iter()
            .find_map(|(f, k)| item.files.get(&f).map(|id| (*id, k)))
            .ok_or("Spotify: нет Ogg Vorbis версии трека")?;
            let file = AudioFile::open(&session, file_id, kbps * 1024 / 8)
                .await
                .map_err(|e| format!("Spotify: загрузка: {e}"))?;
            let total = file
                .get_stream_loader_controller()
                .map(|c| c.len() as u64)
                .map_err(|e| format!("Spotify: {e}"))?;
            let key = session
                .audio_key()
                .request(track_id, file_id)
                .await
                .map_err(|e| format!("Spotify: ключ: {e}"))?;
            let mut inner = AudioDecrypt::new(Some(key), file);
            inner
                .seek(SeekFrom::Start(OGG_HEADER_END))
                .map_err(|e| e.to_string())?;
            Ok(Box::new(SpotifyMedia {
                inner: Mutex::new(inner),
                len: total.saturating_sub(OGG_HEADER_END),
                pos: 0,
            }) as Box<dyn MediaSource>)
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        #[test]
        fn album_tracks_take_name_and_cover_from_the_album() {
            let header = json!({
                "name": "Album",
                "images": [
                    {"url": "big", "width": 640},
                    {"url": "mid", "width": 300},
                    {"url": "small", "width": 64}
                ]
            });
            let item = json!({
                "uri": "spotify:track:abc",
                "name": "Song",
                "duration_ms": 61_000,
                "artists": [{"name": "A"}, {"name": "B"}]
            });
            let t = parse_track(&item, Some(&header)).unwrap();
            assert_eq!(t.album, "Album");
            assert_eq!(t.artist, "A, B");
            assert_eq!(t.cover_url.as_deref(), Some("mid"));
        }

        #[test]
        fn local_files_episodes_and_null_playlists_are_skipped() {
            let local = json!({"uri": "spotify:local:x", "name": "x"});
            let episode = json!({"uri": "spotify:episode:x", "name": "x"});
            assert!(parse_track(&local, None).is_none());
            assert!(parse_track(&episode, None).is_none());
            assert!(parse_playlist(&serde_json::Value::Null).is_none());
            let p = json!({
                "id": "p1", "name": "Mix",
                "owner": {"display_name": "me"},
                "tracks": {"total": 12}
            });
            let c = parse_playlist(&p).unwrap();
            assert_eq!(
                (c.kind, c.by.as_str(), c.total),
                (SpKind::Playlist, "me", 12)
            );
        }

        #[test]
        fn ids_cannot_escape_the_api_path() {
            assert_eq!(safe_id("37i9dQZF1DX/../me?x=1"), "37i9dQZF1DXmex1");
        }
    }
}
