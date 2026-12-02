use super::model::{SearchResponse, RawTrack, YmTrackItem};
use md5::{Digest, Md5};
use serde::Deserialize;
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const API: &str = "https://api.music.yandex.net";
const OAUTH: &str = "https://oauth.yandex.ru";
const SIGN_SALT: &str = "XGRlBW9FXlekgbPrRHuSiA";
// Публичные OAuth-креды официального Android-приложения Яндекс Музыки.
const CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";
const CLIENT_SECRET: &str = "53bc75238f0c4d08a118e51fe9203300";
const DEVICE_NAME: &str = "term-player";

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("Mozilla/5.0")
        .build()
        .new_agent()
}

pub fn search(agent: &ureq::Agent, text: &str) -> Result<Vec<YmTrackItem>, String> {
    let mut url = url::Url::parse(&format!("{API}/search"))
        .map_err(|_| "Некорректный адрес поиска Яндекс Музыки")?;
    url.query_pairs_mut()
        .append_pair("text", text)
        .append_pair("type", "all")
        .append_pair("page", "0")
        .append_pair("nocorrect", "false");
    let mut response = agent
        .get(url.as_str())
        .header("Accept", "application/json")
        .call()
        .map_err(|_| "Яндекс Музыка недоступна. Проверь интернет")?;
    if !response.status().is_success() {
        return Err(format!(
            "Поиск Яндекс Музыки: HTTP {}",
            response.status().as_u16()
        ));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|_| "Некорректный ответ поиска Яндекс Музыки")?;
    let parsed = parse_search(&body).map_err(|_| "Некорректный ответ поиска Яндекс Музыки")?;
    let tracks = parsed
        .result
        .and_then(|result| result.tracks)
        .map(|block| block.results)
        .unwrap_or_default();
    Ok(tracks.into_iter().map(YmTrackItem::from).collect())
}

/// Яндекс иногда присылает повторяющиеся ключи (например, `albums`), а serde
/// на структурах такое отвергает. Поэтому сначала схлопываем JSON в `Value`,
/// где дубликаты перезаписываются, и только потом разбираем структуру.
fn parse_search(body: &[u8]) -> serde_json::Result<SearchResponse> {
    let value: serde_json::Value = serde_json::from_slice(body)?;
    serde_json::from_value(value)
}

#[derive(Debug)]
pub struct ResolvedYm {
    pub url: String,
    pub ext: String,
}

#[derive(Debug, Deserialize)]
struct DownloadInfoResponse {
    result: Option<Vec<DownloadVariant>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadVariant {
    codec: String,
    #[serde(default)]
    bitrate_in_kbps: u32,
    #[serde(default)]
    preview: bool,
    download_info_url: String,
}

/// Просит у Яндекса варианты загрузки и собирает подписанную прямую ссылку.
///
/// Без токена сервис отдаёт только 30-секундный фрагмент, поэтому вход нужен
/// для полноценного проигрывания (и для 320 kbps / FLAC с подпиской).
pub fn resolve(
    agent: &ureq::Agent,
    item: &YmTrackItem,
    token: Option<&str>,
) -> Result<ResolvedYm, String> {
    let track_id = item.api_id();
    let mut request = agent.get(format!("{API}/tracks/{track_id}/download-info"));
    if let Some(token) = token.filter(|token| !token.is_empty()) {
        request = request.header("Authorization", &format!("OAuth {token}"));
    }
    let mut response = request
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|_| "Яндекс Музыка недоступна. Проверь интернет")?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => {
            return Err("Яндекс Музыка просит войти: нажми L на вкладке «яндекс»".into());
        }
        code => return Err(format!("Яндекс Музыка: HTTP {code}")),
    }
    let parsed: DownloadInfoResponse = response
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекс Музыки")?;
    let variants = parsed
        .result
        .filter(|variants| !variants.is_empty())
        .ok_or("Яндекс Музыка не отдала ссылку на этот трек")?;
    let best = variants
        .iter()
        .filter(|variant| !variant.preview)
        .max_by_key(|variant| (codec_rank(&variant.codec), variant.bitrate_in_kbps))
        .or_else(|| {
            variants
                .iter()
                .max_by_key(|variant| (codec_rank(&variant.codec), variant.bitrate_in_kbps))
        })
        .ok_or("Яндекс Музыка не отдала ссылку на этот трек")?;

    let mut xml = String::new();
    let mut xml_response = agent
        .get(&best.download_info_url)
        .call()
        .map_err(|_| "Не удалось получить ссылку на поток Яндекс Музыки")?;
    xml_response
        .body_mut()
        .as_reader()
        .take(64 * 1024)
        .read_to_string(&mut xml)
        .map_err(|_| "Не удалось прочитать ссылку на поток Яндекс Музыки")?;

    let host = tag(&xml, "host").ok_or("Яндекс Музыка: в ответе нет host")?;
    let path = tag(&xml, "path").ok_or("Яндекс Музыка: в ответе нет path")?;
    let ts = tag(&xml, "ts").ok_or("Яндекс Музыка: в ответе нет ts")?;
    let s = tag(&xml, "s").ok_or("Яндекс Музыка: в ответе нет s")?;
    let sign = format!(
        "{:x}",
        Md5::digest(format!("{SIGN_SALT}{}{s}", &path[1..]).as_bytes())
    );
    Ok(ResolvedYm {
        url: format!("https://{host}/get-mp3/{sign}/{ts}{path}"),
        ext: ext_for(&best.codec),
    })
}

fn codec_rank(codec: &str) -> u8 {
    match codec {
        "flac" | "flac-mp4" => 5,
        "aac" | "aac-mp4" => 4,
        "he-aac" | "he-aac-mp4" => 3,
        "mp3" => 2,
        _ => 1,
    }
}

fn ext_for(codec: &str) -> String {
    match codec {
        "flac" => "flac",
        "flac-mp4" | "aac-mp4" | "he-aac-mp4" => "m4a",
        "aac" | "he-aac" => "aac",
        _ => "mp3",
    }
    .to_string()
}

fn tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let value = xml[start..end].trim();
    (!value.is_empty()).then(|| value.to_string())
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    #[serde(alias = "verification_uri")]
    pub verification_url: String,
    #[serde(default = "default_interval")]
    pub interval: u64,
    #[serde(default = "default_expiry")]
    pub expires_in: u64,
}

fn default_interval() -> u64 {
    5
}

fn default_expiry() -> u64 {
    300
}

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
        return Err(format!(
            "Яндекс OAuth: HTTP {}",
            response.status().as_u16()
        ));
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
    if let Some(token) = reply.access_token.filter(|token| !token.is_empty()) {
        return Ok(TokenPoll::Token(token));
    }
    match reply.error.as_deref() {
        Some("authorization_pending") => Ok(TokenPoll::Pending),
        Some("access_denied") => Err("Вход в Яндекс Музыку отклонён".into()),
        Some("expired_token") => Err("Код входа истёк. Попробуй снова".into()),
        Some(other) => Err(format!("Яндекс OAuth: {other}")),
        None if status != 200 => Err(format!("Яндекс OAuth: HTTP {status}")),
        None => Err("Некорректный ответ Яндекс OAuth".into()),
    }
}

// ----- Аккаунт / uid --------------------------------------------------------

#[derive(Deserialize)]
struct StatusResponse {
    result: Option<AccountResult>,
}

#[derive(Deserialize)]
struct AccountResult {
    account: Option<Account>,
}

#[derive(Deserialize)]
struct Account {
    uid: u64,
}

pub fn fetch_uid(agent: &ureq::Agent, token: &str) -> Result<u64, String> {
    let mut r = agent
        .get(format!("{API}/account/status"))
        .header("Authorization", format!("OAuth {token}"))
        .call()
        .map_err(|_| "Сервер недоступен")?;
    let parsed: StatusResponse = r
        .body_mut()
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (статус аккаунта)")?;
    parsed
        .result
        .and_then(|r| r.account)
        .map_or(Err("Не удалось получить uid".to_string()), |a| Ok(a.uid))
}

// ----- Плейлисты ------------------------------------------------------------

#[derive(Deserialize)]
struct PlaylistsResp {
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
) -> Result<Vec<crate::core::ym::model::YmPlaylist>, String> {
    let mut r = agent
        .get(format!("{API}/users/{uid}/playlists/list"))
        .header("Authorization", format!("OAuth {token}"))
        .call()
        .map_err(|_| "Сервер недоступен")?;
    let parsed: PlaylistsResp = r
        .body_mut()
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (плейлисты)")?;
    Ok(parsed
        .result
        .into_iter()
        .map(|p| crate::core::ym::model::YmPlaylist {
            kind: p.kind,
            title: p.title.unwrap_or_default(),
            track_count: p.track_count.unwrap_or_default(),
        })
        .collect())
}

// ----- Массовое получение треков --------------------------------------------

/// Ответ `/tracks?track-ids=...` — массив полных треков, а не обёртка `{tracks:{results}}`.
#[derive(Deserialize)]
struct TracksBatch {
    result: Vec<RawTrack>,
}

/// Размер батча: длинные списки лайков не влезают в один URL.
const TRACKS_CHUNK: usize = 100;

pub fn fetch_tracks(
    agent: &ureq::Agent,
    ids: &[String],
    token: &str,
) -> Result<Vec<YmTrackItem>, String> {
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(TRACKS_CHUNK) {
        let ids_str = chunk.join(",");
        let mut r = agent
            .get(format!("{API}/tracks?track-ids={ids_str}"))
            .header("Authorization", format!("OAuth {token}"))
            .call()
            .map_err(|_| "Сервер недоступен")?;
        let parsed: TracksBatch = r
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_json()
            .map_err(|_| "Некорректный ответ Яндекса (batch)")?;
        out.extend(parsed.result.into_iter().map(YmTrackItem::from));
    }
    Ok(out)
}

// ----- Лайки ----------------------------------------------------------------

/// API возвращает короткие треки, где `id` и `albumId` — строки.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTrackShort {
    #[serde(deserialize_with = "crate::core::ym::model::de_u64")]
    id: u64,
    #[serde(default, deserialize_with = "crate::core::ym::model::de_opt_u64")]
    album_id: Option<u64>,
}

#[derive(Deserialize)]
struct LikesResponse {
    result: Option<TracksListResult>,
}

#[derive(Deserialize)]
struct TracksListResult {
    library: Option<LibraryBlock>,
}

#[derive(Deserialize)]
struct LibraryBlock {
    tracks: Vec<RawTrackShort>,
}

pub fn fetch_likes_tracks(
    agent: &ureq::Agent,
    uid: u64,
    token: &str,
) -> Result<Vec<YmTrackItem>, String> {
    let mut r = agent
        .get(format!("{API}/users/{uid}/likes/tracks"))
        .header("Authorization", format!("OAuth {token}"))
        .call()
        .map_err(|_| "Сервер недоступен")?;
    let parsed: LikesResponse = r
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (лайки)")?;
    let short_tracks = parsed
        .result
        .and_then(|r| r.library)
        .map(|l| l.tracks)
        .unwrap_or_default();
    let ids = short_tracks
        .iter()
        .map(|st| {
            if let Some(a) = st.album_id {
                format!("{}:{a}", st.id)
            } else {
                st.id.to_string()
            }
        })
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    fetch_tracks(agent, &ids, token)
}

// ----- Треки из плейлиста ---------------------------------------------------

#[derive(Deserialize)]
struct PlaylistDetailResp {
    result: Option<PlaylistDetail>,
}

#[derive(Deserialize)]
struct PlaylistDetail {
    #[serde(default)]
    tracks: Vec<PlaylistTrackWrapper>,
}

/// В плейлисте трек завёрнут в объект `{id, track: {...}}`.
#[derive(Deserialize)]
struct PlaylistTrackWrapper {
    track: Option<RawTrack>,
}

pub fn fetch_playlist_tracks(
    agent: &ureq::Agent,
    uid: u64,
    kind: u32,
    token: &str,
) -> Result<Vec<YmTrackItem>, String> {
    let mut r = agent
        .get(format!("{API}/users/{uid}/playlists/{kind}"))
        .header("Authorization", format!("OAuth {token}"))
        .call()
        .map_err(|_| "Сервер недоступен")?;
    let parsed: PlaylistDetailResp = r
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (плейлист)")?;
    Ok(parsed
        .result
        .map(|r| {
            r.tracks
                .into_iter()
                .filter_map(|wrapper| wrapper.track)
                .map(YmTrackItem::from)
                .collect()
        })
        .unwrap_or_default())
}

// ----- Волна (станция) ------------------------------------------------------

#[derive(Deserialize)]
struct WaveResp {
    result: Option<StationTracksResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StationTracksResult {
    #[serde(default)]
    sequence: Vec<WaveSequence>,
    #[serde(default)]
    batch_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WaveSequence {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    track: Option<RawTrack>,
}

pub fn fetch_wave_tracks(
    agent: &ureq::Agent,
    station: &str,
    batch_id: Option<&str>,
    token: &str,
) -> Result<(Vec<YmTrackItem>, Option<String>), String> {
    let mut url = format!("{API}/rotor/station/{station}/tracks?settings2=true");
    if let Some(bid) = batch_id.filter(|b| !b.is_empty()) {
        url = format!("{url}&batch-id={bid}");
    }
    let mut r = agent
        .get(&url)
        .header("Authorization", format!("OAuth {token}"))
        .call()
        .map_err(|_| "Сервер недоступен")?;
    let parsed: WaveResp = r
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_json()
        .map_err(|_| "Некорректный ответ Яндекса (волна)")?;
    if let Some(res) = parsed.result {
        let tracks: Vec<YmTrackItem> = res
            .sequence
            .into_iter()
            .filter(|s| s.kind == "track")
            .filter(|s| s.track.is_some())
            .map(|s| s.track.unwrap())
            .map(YmTrackItem::from)
            .collect::<Vec<_>>();
        let next = if res.batch_id.is_empty() { None } else { Some(res.batch_id) };
        Ok((tracks, next))
    } else {
        Ok((Vec::new(), None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_download_path_like_official_client() {
        // Данные из ответа storage.mds.yandex.net/file-download-info/...
        let path = "/get-mp3/abc/123";
        let sign = format!(
            "{:x}",
            Md5::digest(format!("{SIGN_SALT}{}{s}", &path[1..], s = "secret").as_bytes())
        );
        assert_eq!(
            sign,
            format!("{:x}", Md5::digest(b"XGRlBW9FXlekgbPrRHuSiAget-mp3/abc/123secret"))
        );
    }

    #[test]
    fn parses_xml_tags() {
        let xml = "<download-info><host>storage.mds.yandex.net</host><path>/get-mp3/x/1</path><ts>abc</ts><s>def</s></download-info>";
        assert_eq!(tag(xml, "host").as_deref(), Some("storage.mds.yandex.net"));
        assert_eq!(tag(xml, "path").as_deref(), Some("/get-mp3/x/1"));
        assert_eq!(tag(xml, "ts").as_deref(), Some("abc"));
        assert_eq!(tag(xml, "s").as_deref(), Some("def"));
    }

    #[test]
    fn duplicate_search_keys_use_the_last_value() {
        // Так выглядит реальный ответ: у трека встречается два ключа `albums`.
        let body = br#"{"result":{"tracks":{"results":[
            {"id":1,"title":"A","durationMs":1000,
             "artists":[{"name":"X"}],
             "albums":[{"id":2}],
             "albums":[{"id":3,"coverUri":"avatars.yandex.net/x/%%"}],
             "coverUri":"avatars.yandex.net/x/%%"}
        ]}}}"#;
        let parsed = parse_search(body).expect("дубликаты не должны ломать разбор");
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
        assert_eq!(item.title, "A");
        assert_eq!(
            item.thumbnail.as_deref(),
            Some("https://avatars.yandex.net/x/400x400")
        );
    }

    #[test]
    fn track_with_string_id_parses_like_the_batch_endpoint() {
        // `/tracks?track-ids=...` шлёт `id` строкой, а `albums[].id` — числом.
        let body = br#"{"result":[{
            "id":"44549570","title":"Leave Her Johnny","durationMs":132290,
            "artists":[{"name":"Nils Brown"}],
            "albums":[{"id":5978470,"coverUri":"avatars.yandex.net/a/%%"}]
        }]}"#;
        let parsed: TracksBatch = serde_json::from_slice(body).unwrap();
        let item = YmTrackItem::from(parsed.result.into_iter().next().unwrap());
        assert_eq!(item.id, 44_549_570);
        assert_eq!(item.album_id, Some(5_978_470));
        assert_eq!(item.api_id(), "44549570:5978470");
    }

    #[test]
    fn playlist_wrapper_unwraps_nested_track() {
        let body = br#"{"result":{"tracks":[
            {"id":289685,"track":{"id":"289685","title":"From Yesterday",
             "durationMs":247970,"artists":[{"name":"30STM"}],
             "albums":[{"id":29420}]}},
            {"id":1,"track":null}
        ]}}"#;
        let parsed: PlaylistDetailResp = serde_json::from_slice(body).unwrap();
        let detail = parsed.result.unwrap();
        let items: Vec<_> = detail
            .tracks
            .into_iter()
            .filter_map(|w| w.track)
            .map(YmTrackItem::from)
            .collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, 289_685);
        assert_eq!(items[0].album_id, Some(29_420));
        assert_eq!(items[0].title, "From Yesterday");
    }

    #[test]
    fn likes_short_track_accepts_string_ids() {
        let body = br#"{"result":{"library":{"tracks":[
            {"id":"44549570","albumId":"5978470"}
        ]}}}"#;
        let parsed: LikesResponse = serde_json::from_slice(body).unwrap();
        let tracks = parsed.result.unwrap().library.unwrap().tracks;
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 44_549_570);
        assert_eq!(tracks[0].album_id, Some(5_978_470));
    }
}
