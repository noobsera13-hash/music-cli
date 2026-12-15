use super::md5::hex_digest;
use super::model::{DeviceCode, RawTrack, YmAccountInfo, YmPlaylist, YmTrackItem};
use serde::Deserialize;
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const API: &str = "https://api.music.yandex.net";
const OAUTH: &str = "https://oauth.yandex.ru";
const SIGN_SALT: &str = "XGRlBW9FXlekgbPrRHuSiA";
// Public OAuth client credentials of the official Yandex Music Android client.
const CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";
const CLIENT_SECRET: &str = "53bc75238f0c4d08a118e51fe9203300";
const DEVICE_NAME: &str = "music-cli";
const TRACKS_CHUNK: usize = 100;

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("Yandex-Music-API")
        .build()
        .new_agent()
}

pub fn build_signed_stream_url(host: &str, path: &str, ts: &str, s: &str) -> String {
    let trimmed_path = path.strip_prefix('/').unwrap_or(path);
    let sign = hex_digest(format!("{SIGN_SALT}{trimmed_path}{s}").as_bytes());
    format!("https://{host}/get-mp3/{sign}/{ts}{path}")
}

#[derive(Debug, Clone)]
pub struct ResolvedYmStream {
    pub url: String,
    pub ext: String,
    pub codec: String,
    pub bitrate_kbps: Option<u32>,
    pub is_preview: bool,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    result: Option<SearchResult>,
}

#[derive(Debug, Deserialize)]
struct SearchResult {
    tracks: Option<TracksBlock>,
}

#[derive(Debug, Deserialize)]
struct TracksBlock {
    #[serde(default)]
    results: Vec<RawTrack>,
}

/// Yandex occasionally emits duplicate JSON keys (e.g. two `albums` keys in one object).
/// Deserializing through `serde_json::Value` first deduplicates keys safely.
fn parse_search(body: &[u8]) -> serde_json::Result<SearchResponse> {
    let value: serde_json::Value = serde_json::from_slice(body)?;
    serde_json::from_value(value)
}

pub fn search(
    agent: &ureq::Agent,
    text: &str,
    token: Option<&str>,
) -> Result<Vec<YmTrackItem>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut url = url::Url::parse(&format!("{API}/search"))
        .map_err(|_| "Некорректный адрес поиска Яндекс Музыки")?;
    url.query_pairs_mut()
        .append_pair("text", text)
        .append_pair("type", "track")
        .append_pair("page", "0")
        .append_pair("nocorrect", "false");
    let mut request = agent.get(url.as_str()).header("Accept", "application/json");
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        request = request.header("Authorization", &format!("OAuth {token}"));
    }
    let mut response = request
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(http_error("Поиск Яндекс Музыки", status));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| "Некорректный ответ поиска Яндекс Музыки")?;
    let parsed = parse_search(&body).map_err(|_| "Некорректный ответ поиска Яндекс Музыки")?;
    let tracks = parsed
        .result
        .and_then(|r| r.tracks)
        .map(|b| b.results)
        .unwrap_or_default();
    Ok(tracks.into_iter().map(YmTrackItem::from).collect())
}

#[derive(Debug, Deserialize)]
struct DownloadInfoResponse {
    result: Option<Vec<DownloadVariant>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadVariant {
    codec: String,
    #[serde(default)]
    bitrate_in_kbps: u32,
    #[serde(default)]
    preview: bool,
    download_info_url: String,
}

fn is_unencrypted_playable_codec(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "mp3" | "aac" | "aac-mp4" | "he-aac" | "he-aac-mp4"
    )
}

fn codec_rank(codec: &str) -> u8 {
    match codec.to_ascii_lowercase().as_str() {
        "aac" | "aac-mp4" => 3,
        "mp3" => 2,
        "he-aac" | "he-aac-mp4" => 1,
        _ => 0,
    }
}

fn ext_for_codec(codec: &str) -> String {
    match codec.to_ascii_lowercase().as_str() {
        "aac-mp4" | "he-aac-mp4" => "m4a",
        "aac" | "he-aac" => "aac",
        _ => "mp3",
    }
    .to_string()
}

fn select_best_variant(variants: &[DownloadVariant]) -> Option<&DownloadVariant> {
    let playable: Vec<&DownloadVariant> = variants
        .iter()
        .filter(|v| is_unencrypted_playable_codec(&v.codec))
        .collect();
    playable
        .iter()
        .copied()
        .filter(|v| !v.preview)
        .max_by_key(|v| (v.bitrate_in_kbps, codec_rank(&v.codec)))
        .or_else(|| {
            playable
                .into_iter()
                .max_by_key(|v| (v.bitrate_in_kbps, codec_rank(&v.codec)))
        })
}

pub fn resolve_stream(
    agent: &ureq::Agent,
    item: &YmTrackItem,
    token: Option<&str>,
) -> Result<ResolvedYmStream, String> {
    if !item.available {
        return Err("Этот трек недоступен для текущего аккаунта Яндекс Музыки".into());
    }
    let track_id = item.api_id();
    let mut request = agent.get(format!("{API}/tracks/{track_id}/download-info"));
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        request = request.header("Authorization", &format!("OAuth {token}"));
    }
    let mut response = request
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(http_error("Яндекс Музыка", status));
    }
    let parsed: DownloadInfoResponse = response
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекс Музыки")?;
    let variants = parsed
        .result
        .filter(|v| !v.is_empty())
        .ok_or("Яндекс Музыка не отдала ссылку на этот трек")?;
    let best = select_best_variant(&variants)
        .ok_or("Яндекс Музыка не вернула поддерживаемый поток для этого трека")?;

    let mut xml = String::new();
    let mut xml_response = agent
        .get(&best.download_info_url)
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|_| "Не удалось получить ссылку на поток Яндекс Музыки")?;
    let xml_status = xml_response.status().as_u16();
    if !(200..300).contains(&xml_status) {
        return Err(http_error("Поток Яндекс Музыки", xml_status));
    }
    xml_response
        .body_mut()
        .as_reader()
        .take(64 * 1024)
        .read_to_string(&mut xml)
        .map_err(|_| "Не удалось прочитать ссылку на поток Яндекс Музыки")?;

    let host = xml_tag(&xml, "host").ok_or("Яндекс Музыка: в ответе нет host")?;
    let path = xml_tag(&xml, "path").ok_or("Яндекс Музыка: в ответе нет path")?;
    let ts = xml_tag(&xml, "ts").ok_or("Яндекс Музыка: в ответе нет ts")?;
    let s = xml_tag(&xml, "s").ok_or("Яндекс Музыка: в ответе нет s")?;
    Ok(ResolvedYmStream {
        url: build_signed_stream_url(&host, &path, &ts, &s),
        ext: ext_for_codec(&best.codec),
        codec: best.codec.clone(),
        bitrate_kbps: (best.bitrate_in_kbps > 0).then_some(best.bitrate_in_kbps),
        is_preview: best.preview,
    })
}

fn xml_tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let value = xml[start..end].trim();
    (!value.is_empty()).then(|| value.to_string())
}

// ----- OAuth Device Code flow -----------------------------------------------

pub fn request_device_code(agent: &ureq::Agent) -> Result<DeviceCode, String> {
    let device_id = format!(
        "{:016x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
            ^ u128::from(std::process::id())
    );
    let mut response = agent
        .post(format!("{OAUTH}/device/code"))
        .config()
        .http_status_as_error(false)
        .build()
        .send_form([
            ("client_id", CLIENT_ID),
            ("device_id", device_id.as_str()),
            ("device_name", DEVICE_NAME),
        ])
        .map_err(|_| "Сервис входа Яндекса недоступен")?;
    if !response.status().is_success() {
        return Err(format!("Яндекс OAuth: HTTP {}", response.status().as_u16()));
    }
    response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекс OAuth".to_string())
}

pub enum TokenPoll {
    Pending,
    Token(String),
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: Option<String>,
    error: Option<String>,
}

pub fn poll_token(agent: &ureq::Agent, device_code: &str) -> Result<TokenPoll, String> {
    let mut response = agent
        .post(format!("{OAUTH}/token"))
        .config()
        .http_status_as_error(false)
        .build()
        .send_form([
            ("grant_type", "device_code"),
            ("code", device_code),
            ("client_id", CLIENT_ID),
            ("client_secret", CLIENT_SECRET),
        ])
        .map_err(|_| "Сервис входа Яндекса недоступен")?;
    let status = response.status().as_u16();
    let reply: TokenReply = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекс OAuth")?;
    if let Some(token) = reply.access_token.filter(|t| !t.is_empty()) {
        return Ok(TokenPoll::Token(token));
    }
    match reply.error.as_deref() {
        Some("authorization_pending") => Ok(TokenPoll::Pending),
        Some("slow_down") => Ok(TokenPoll::Pending),
        Some("access_denied") => Err("Вход в Яндекс Музыку отклонён".into()),
        Some("expired_token") => Err("Код входа истёк. Попробуй снова".into()),
        Some(other) => Err(format!("Яндекс OAuth: {other}")),
        None if status != 200 => Err(format!("Яндекс OAuth: HTTP {status}")),
        None => Err("Некорректный ответ Яндекс OAuth".into()),
    }
}

// ----- Account status -------------------------------------------------------

#[derive(Deserialize)]
struct StatusResponse {
    result: Option<StatusResult>,
}

#[derive(Deserialize)]
struct StatusResult {
    account: Option<StatusAccount>,
    plus: Option<StatusPlus>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StatusAccount {
    uid: u64,
    #[serde(default)]
    login: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    full_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StatusPlus {
    #[serde(default)]
    has_plus: bool,
}

pub fn fetch_account_status(agent: &ureq::Agent, token: &str) -> Result<YmAccountInfo, String> {
    let mut response = agent
        .get(format!("{API}/account/status"))
        .header("Authorization", &format!("OAuth {token}"))
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(http_error("Аккаунт Яндекс Музыки", status));
    }
    let parsed: StatusResponse = response
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (статус аккаунта)")?;
    let result = parsed
        .result
        .ok_or("Яндекс Музыка не вернула данные аккаунта")?;
    let account = result
        .account
        .ok_or("Токен не подходит для аккаунта Яндекс Музыки")?;
    let login = account.login.unwrap_or_default();
    let display_name = account
        .display_name
        .or(account.full_name)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if login.is_empty() {
                format!("uid:{}", account.uid)
            } else {
                login.clone()
            }
        });
    Ok(YmAccountInfo {
        uid: account.uid,
        login,
        display_name,
        has_plus: result.plus.is_some_and(|p| p.has_plus),
    })
}

// ----- Playlists ------------------------------------------------------------

#[derive(Deserialize)]
struct PlaylistsResp {
    #[serde(default)]
    result: Vec<RawPlaylist>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPlaylist {
    kind: u32,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    track_count: Option<u32>,
}

pub fn fetch_playlists(
    agent: &ureq::Agent,
    uid: u64,
    token: &str,
) -> Result<Vec<YmPlaylist>, String> {
    let mut response = agent
        .get(format!("{API}/users/{uid}/playlists/list"))
        .header("Authorization", &format!("OAuth {token}"))
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(http_error("Плейлисты Яндекс Музыки", status));
    }
    let parsed: PlaylistsResp = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (плейлисты)")?;
    Ok(parsed
        .result
        .into_iter()
        .map(|p| YmPlaylist {
            kind: p.kind,
            title: p
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| format!("Плейлист #{}", p.kind)),
            track_count: p.track_count.unwrap_or_default(),
        })
        .collect())
}

fn loose_track(value: &serde_json::Value) -> Option<YmTrackItem> {
    let mut track = value;
    for _ in 0..4 {
        if let Some(inner) = track.get("track").or_else(|| track.get("item")) {
            track = inner;
        } else {
            break;
        }
    }
    let object = track.as_object()?;
    let mut clean = serde_json::Map::new();
    for key in ["id", "type", "title", "version", "coverUri"] {
        if let Some(value) = object
            .get(key)
            .filter(|v| v.is_string() || key == "id" && v.is_number())
        {
            clean.insert(key.into(), value.clone());
        }
    }
    if !clean.contains_key("type")
        && let Some(kind) = object
            .get("trackType")
            .or_else(|| value.get("type"))
            .filter(|kind| kind.is_string())
    {
        clean.insert("type".into(), kind.clone());
    }
    for (key, valid) in [
        (
            "durationMs",
            serde_json::Value::is_u64 as fn(&serde_json::Value) -> bool,
        ),
        ("available", serde_json::Value::is_boolean),
    ] {
        if let Some(value) = object.get(key).filter(|value| valid(value)) {
            clean.insert(key.into(), value.clone());
        }
    }
    for (key, fields) in [
        ("artists", &["name"][..]),
        ("albums", &["id", "title", "coverUri"][..]),
    ] {
        if let Some(values) = object.get(key).and_then(serde_json::Value::as_array) {
            let entries = values
                .iter()
                .filter_map(|value| value.as_object())
                .map(|value| {
                    serde_json::Value::Object(
                        fields
                            .iter()
                            .filter_map(|key| {
                                let field = value.get(*key)?;
                                (field.is_string() || (*key == "id" && field.is_number()))
                                    .then(|| ((*key).into(), field.clone()))
                            })
                            .collect(),
                    )
                })
                .collect();
            clean.insert(key.into(), serde_json::Value::Array(entries));
        }
    }
    let mut track: YmTrackItem =
        serde_json::from_value::<RawTrack>(serde_json::Value::Object(clean))
            .ok()?
            .into();
    if track.album_id.is_none() {
        track.album_id = object
            .get("id")
            .and_then(serde_json::Value::as_str)
            .and_then(|id| id.split_once(':')?.1.parse().ok());
    }
    Some(track)
}

fn playlist_tracks(value: &serde_json::Value) -> Vec<YmTrackItem> {
    let result = &value["result"];
    let result = result
        .as_array()
        .and_then(|lists| lists.first())
        .unwrap_or(result);
    result
        .pointer("/playlist/tracks")
        .or_else(|| result.get("tracks"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(loose_track)
        .collect()
}

pub fn fetch_playlist_tracks(
    agent: &ureq::Agent,
    uid: u64,
    kind: u32,
    token: &str,
) -> Result<Vec<YmTrackItem>, String> {
    let mut response = agent
        .get(format!("{API}/users/{uid}/playlists/{kind}"))
        .header("Authorization", &format!("OAuth {token}"))
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(http_error("Плейлист Яндекс Музыки", status));
    }
    let parsed: serde_json::Value = response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (плейлист)")?;
    Ok(playlist_tracks(&parsed))
}

// ----- Likes & Batch tracks -------------------------------------------------

pub fn fetch_tracks(
    agent: &ureq::Agent,
    ids: &[String],
    token: &str,
) -> Result<Vec<YmTrackItem>, String> {
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(TRACKS_CHUNK) {
        let ids_str = chunk.join(",");
        let mut response = agent
            .get(format!("{API}/tracks?track-ids={ids_str}"))
            .header("Authorization", &format!("OAuth {token}"))
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .map_err(network_error)?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(http_error("Загрузка треков Яндекс Музыки", status));
        }
        let parsed: serde_json::Value = response
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_json()
            .map_err(|_| "Некорректный ответ Яндекса (треки)")?;
        out.extend(
            parsed["result"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(loose_track),
        );
    }
    Ok(out)
}

pub fn fetch_likes_tracks(
    agent: &ureq::Agent,
    uid: u64,
    token: &str,
) -> Result<Vec<YmTrackItem>, String> {
    let mut response = agent
        .get(format!("{API}/users/{uid}/likes/tracks"))
        .header("Authorization", &format!("OAuth {token}"))
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(http_error("Лайки Яндекс Музыки", status));
    }
    let parsed: serde_json::Value = response
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (лайки)")?;
    let likes = like_entries(&parsed);
    let ids: Vec<_> = likes
        .iter()
        .filter(|(_, track)| track.kind.as_deref() != Some("album"))
        .map(|(_, item)| item.api_id())
        .collect();
    let mut tracks: std::collections::HashMap<_, _> = fetch_tracks(agent, &ids, token)?
        .into_iter()
        .map(|item| (item.id, item))
        .collect();
    Ok(likes
        .into_iter()
        .map(|(id, stub)| {
            if stub.kind.as_deref() == Some("album") {
                return stub;
            }
            let Some(mut item) = tracks.remove(&id) else {
                return stub;
            };
            if let Some(kind) = stub.kind.filter(|kind| kind != "track") {
                item.kind = Some(kind);
            }
            item
        })
        .collect())
}

fn like_entries(value: &serde_json::Value) -> Vec<(u64, YmTrackItem)> {
    value
        .pointer("/result/library/tracks")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let raw = entry
                .get("track")
                .or_else(|| entry.get("item"))
                .unwrap_or(entry);
            let mut item = loose_track(entry)?;
            item.album_id = item.album_id.or_else(|| {
                raw.get("albumId")
                    .and_then(|id| id.as_u64().or_else(|| id.as_str()?.parse().ok()))
            });
            if item.kind.as_deref() == Some("album") {
                item.available = false;
                if raw
                    .get("title")
                    .and_then(serde_json::Value::as_str)
                    .is_none()
                {
                    item.title = format!("Альбом · {}", item.id);
                }
            }
            Some((item.id, item))
        })
        .collect()
}

pub fn set_track_liked(
    agent: &ureq::Agent,
    uid: u64,
    token: &str,
    track_id: &str,
    liked: bool,
) -> Result<(), String> {
    let action = if liked { "add-multiple" } else { "remove" };
    let response = agent
        .post(format!("{API}/users/{uid}/likes/tracks/{action}"))
        .header("Authorization", &format!("OAuth {token}"))
        .config()
        .http_status_as_error(false)
        .build()
        .send_form([("track-ids", track_id)])
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(http_error("Лайки Яндекс Музыки", status))
    }
}

// ----- My Wave (Rotor station) ----------------------------------------------

#[derive(Debug)]
enum RotorError {
    UnknownSession,
    Request(String),
}

pub type WaveBatch = (Vec<YmTrackItem>, Option<String>);

#[derive(Default)]
pub struct Rotor {
    session: Option<String>,
}

impl Rotor {
    pub fn load(
        &mut self,
        agent: &ureq::Agent,
        token: &str,
        queue: &[String],
        append: bool,
    ) -> Result<WaveBatch, String> {
        self.load_with(queue, append, |session, action, body| {
            rotor_post(agent, token, session, action, body)
        })
    }

    fn load_with(
        &mut self,
        queue: &[String],
        append: bool,
        mut post: impl FnMut(
            Option<&str>,
            &str,
            serde_json::Value,
        ) -> Result<serde_json::Value, RotorError>,
    ) -> Result<WaveBatch, String> {
        if !append {
            self.session = None;
        }
        if let Some(session) = self.session.as_deref() {
            match post(
                Some(session),
                "tracks",
                serde_json::json!({"queue": queue, "feedbacks": []}),
            ) {
                Ok(value) => return Ok(rotor_batch(&value["result"])),
                Err(RotorError::UnknownSession) => self.session = None,
                Err(RotorError::Request(message)) => return Err(message),
            }
        }
        let value = post(
            None,
            "new",
            serde_json::json!({
                "seeds": ["user:onyourwave"], "includeTracksInResponse": true, "queue": queue,
            }),
        )
        .map_err(|error| match error {
            RotorError::UnknownSession => "Яндекс не открыл новую сессию «Моей волны»".to_owned(),
            RotorError::Request(message) => message,
        })?;
        let result = &value["result"];
        self.session = result["radioSessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        if self.session.is_none() {
            return Err("Ответ «Моей волны» не содержит ID сессии".into());
        }
        Ok(rotor_batch(result))
    }

    pub fn feedback(
        &mut self,
        agent: &ureq::Agent,
        token: &str,
        batch: Option<&str>,
        event: &str,
        track: Option<&str>,
        played: Option<f64>,
    ) {
        let Some(session) = self.session.as_deref() else {
            return;
        };
        let mut payload = serde_json::json!({"type": event, "timestamp": current_iso_timestamp()});
        if let Some(track) = track {
            payload["trackId"] = track.into();
        }
        if let Some(played) = played {
            payload["totalPlayedSeconds"] = played.max(0.0).into();
        }
        let mut body = serde_json::json!({"event": payload});
        if let Some(batch) = batch {
            body["batchId"] = batch.into();
        }
        if matches!(
            rotor_post(agent, token, Some(session), "feedback", body),
            Err(RotorError::UnknownSession)
        ) {
            self.session = None;
        }
    }
}

fn unknown_session(body: &serde_json::Value) -> bool {
    body.pointer("/result/unknownSession")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
        || body
            .pointer("/error/name")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|name| name.replace('_', "").eq_ignore_ascii_case("unknownSession"))
}

fn rotor_batch(result: &serde_json::Value) -> WaveBatch {
    let tracks = result["sequence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(loose_track)
        .filter(|item| item.available && item.is_music())
        .collect();
    let batch = result["batchId"]
        .as_str()
        .filter(|batch| !batch.is_empty())
        .map(str::to_owned);
    (tracks, batch)
}

fn rotor_post(
    agent: &ureq::Agent,
    token: &str,
    session: Option<&str>,
    action: &str,
    body: serde_json::Value,
) -> Result<serde_json::Value, RotorError> {
    let mut url = url::Url::parse(&format!("{API}/rotor/session/")).expect("constant Yandex API");
    url.path_segments_mut()
        .expect("Yandex API supports path segments")
        .pop_if_empty()
        .extend(session)
        .push(action);
    let mut response = agent
        .post(url.as_str())
        .header("Authorization", &format!("OAuth {token}"))
        .config()
        .http_status_as_error(false)
        .build()
        .send_json(body)
        .map_err(|err| RotorError::Request(network_error(err).into()))?;
    let status = response.status().as_u16();
    if status == 204 {
        return Ok(serde_json::Value::Null);
    }
    let value = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_json()
        .ok();
    if value.as_ref().is_some_and(unknown_session) {
        return Err(RotorError::UnknownSession);
    }
    if !(200..300).contains(&status) {
        return Err(RotorError::Request(http_error(
            "Моя волна Яндекс Музыки",
            status,
        )));
    }
    value.ok_or_else(|| RotorError::Request("Некорректный ответ Яндекса (Моя волна)".into()))
}

fn current_iso_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    iso_timestamp(secs)
}

fn iso_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn network_error(error: ureq::Error) -> &'static str {
    // Transport errors may contain private URLs or proxy details.
    match error {
        ureq::Error::Timeout(_) => "Яндекс Музыка не ответила вовремя. Повтори попытку",
        ureq::Error::Io(err) if err.kind() == std::io::ErrorKind::TimedOut => {
            "Яндекс Музыка не ответила вовремя. Повтори попытку"
        }
        ureq::Error::HostNotFound => "Не удалось найти сервер Яндекс Музыки. Проверь DNS",
        ureq::Error::InvalidProxyUrl | ureq::Error::ConnectProxyFailed(_) => {
            "Яндекс Музыка недоступна через прокси. Проверь настройки прокси"
        }
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::TlsRequired => {
            "Не удалось установить защищённое соединение с Яндекс Музыкой"
        }
        _ => "Не удалось подключиться к Яндекс Музыке. Проверь сеть и настройки прокси",
    }
}

fn http_error(context: &str, status: u16) -> String {
    match status {
        401 | 403 => format!("{context}: требуется вход в аккаунт (нажми L)"),
        404 => format!("{context}: ресурс не найден"),
        429 => format!("{context}: слишком много запросов, попробуй позже"),
        code => format!("{context}: HTTP {code}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_errors_distinguish_timeouts_and_hide_private_diagnostics() {
        let timeout = network_error(ureq::Error::Timeout(ureq::Timeout::Connect));
        assert!(timeout.contains("вовремя"));
        assert!(network_error(ureq::Error::HostNotFound).contains("DNS"));
        let proxy = network_error(ureq::Error::ConnectProxyFailed("private details".into()));
        assert!(proxy.contains("прокси"));
        assert!(!proxy.contains("private"));
        assert!(!network_error(ureq::Error::Tls("private")).contains("private"));
    }

    #[test]
    fn playlist_skips_unusable_rows_and_keeps_good_nested_and_flat_tracks() {
        let response = serde_json::json!({"result": {"playlist": {"tracks": [
            {"track": {"id": "41:7", "title": "Music", "artists": [null, {"name": "Author"}], "albums": null}},
            {"item": {"track": {"id": 42, "trackType": "podcast", "durationMs": "unknown"}}},
            {"id": "invalid"}, null, {"meta": {"wrong": true}},
            {"id": 43, "title": "Flat", "albums": [{"id": 7, "title": "Album"}]}
        ]}}});
        let tracks = playlist_tracks(&response);
        assert_eq!(
            tracks.iter().map(|track| track.id).collect::<Vec<_>>(),
            [41, 42, 43]
        );
        assert_eq!(tracks[0].artist, "Author");
        assert_eq!(tracks[0].api_id(), "41:7");
        assert!(!tracks[1].is_music());
        assert_eq!(tracks[2].api_id(), "43:7");
        assert!(playlist_tracks(&serde_json::json!({"result": {"tracks": null}})).is_empty());
    }

    #[test]
    fn likes_keep_non_music_types_for_the_toggle_without_treating_albums_as_tracks() {
        let response = serde_json::json!({"result":{"library":{"tracks":[
            {"id": 41, "albumId": "7"},
            {"id": "42", "type": "podcast"},
            {"id": 43, "type": "audiobook"},
            {"id": 44, "type": "album", "title": "Collection"},
            {"missing": true}
        ]}}});
        let entries = like_entries(&response);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].1.api_id(), "41:7");
        assert_eq!(
            entries.iter().filter(|(_, item)| item.is_music()).count(),
            1
        );
        assert_eq!(entries[3].1.title, "Collection");
        assert!(!entries[3].1.available);
    }

    #[test]
    fn expired_rotor_session_restarts_once_with_the_same_history_and_a_fresh_batch() {
        let mut rotor = Rotor {
            session: Some("expired".into()),
        };
        let queue = vec!["41:7".to_owned(), "42".to_owned()];
        let mut calls = Vec::new();
        let (tracks, id) = rotor.load_with(&queue, true, |session, action, body| {
            assert_eq!(body["queue"], serde_json::json!(queue));
            calls.push((session.map(str::to_owned), action.to_owned()));
            if action == "tracks" {
                assert!(unknown_session(&serde_json::json!({"error": {"name": "unknown_session"}})));
                return Err(RotorError::UnknownSession);
            }
            Ok(serde_json::json!({"result": {"radioSessionId": "fresh", "batchId": "next", "sequence": [
                {"type": "track", "track": {"id": 43, "title": "Next"}}
            ]}}))
        }).unwrap();
        assert_eq!(
            calls,
            [
                (Some("expired".into()), "tracks".into()),
                (None, "new".into())
            ]
        );
        assert_eq!(rotor.session.as_deref(), Some("fresh"));
        assert_eq!(id.as_deref(), Some("next"));
        assert_eq!(tracks[0].id, 43);
    }

    #[test]
    fn signs_download_path_like_official_client() {
        let url = build_signed_stream_url(
            "storage.mds.yandex.net",
            "/get-mp3/abc/123",
            "000628a0",
            "secret",
        );
        let expected_sign = hex_digest(b"XGRlBW9FXlekgbPrRHuSiAget-mp3/abc/123secret");
        assert_eq!(
            url,
            format!(
                "https://storage.mds.yandex.net/get-mp3/{expected_sign}/000628a0/get-mp3/abc/123"
            )
        );
    }

    #[test]
    fn selects_best_unencrypted_non_preview_variant() {
        let variants = vec![
            DownloadVariant {
                codec: "mp3".into(),
                bitrate_in_kbps: 192,
                preview: false,
                download_info_url: "u1".into(),
            },
            DownloadVariant {
                codec: "mp3".into(),
                bitrate_in_kbps: 320,
                preview: true,
                download_info_url: "u2".into(),
            },
            DownloadVariant {
                codec: "flac".into(),
                bitrate_in_kbps: 1000,
                preview: false,
                download_info_url: "u3".into(),
            },
            DownloadVariant {
                codec: "aac".into(),
                bitrate_in_kbps: 256,
                preview: false,
                download_info_url: "u4".into(),
            },
        ];
        let best = select_best_variant(&variants).unwrap();
        assert_eq!(best.codec, "aac");
        assert_eq!(best.bitrate_in_kbps, 256);
        assert!(!best.preview);
    }

    #[test]
    fn duplicate_search_keys_do_not_break_parsing() {
        let body = br#"{"result":{"tracks":{"results":[
            {"id":1,"title":"A","durationMs":1000,
             "artists":[{"name":"X"}],
             "albums":[{"id":2}],
             "albums":[{"id":3,"title":"Alb","coverUri":"avatars.yandex.net/x/%%"}],
             "coverUri":"avatars.yandex.net/x/%%"}
        ]}}}"#;
        let parsed = parse_search(body).unwrap();
        let raw = parsed
            .result
            .unwrap()
            .tracks
            .unwrap()
            .results
            .into_iter()
            .next()
            .unwrap();
        let item = YmTrackItem::from(raw);
        assert_eq!(item.id, 1);
        assert_eq!(item.album_id, Some(3));
        assert_eq!(item.album, "Alb");
        assert_eq!(
            item.cover_url.as_deref(),
            Some("https://avatars.yandex.net/x/400x400")
        );
    }

    #[test]
    fn parses_xml_tags() {
        let xml = "<download-info><host>s.mds.yandex.net</host><path>/get-mp3/x/1</path><ts>abc</ts><s>def</s></download-info>";
        assert_eq!(xml_tag(xml, "host").as_deref(), Some("s.mds.yandex.net"));
        assert_eq!(xml_tag(xml, "path").as_deref(), Some("/get-mp3/x/1"));
        assert_eq!(xml_tag(xml, "ts").as_deref(), Some("abc"));
        assert_eq!(xml_tag(xml, "s").as_deref(), Some("def"));
    }
}
