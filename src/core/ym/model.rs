use serde::Deserialize;
use serde::Deserializer;
use serde::de::Error as _;

/// Яндекс отдаёт идентификаторы то числом, то строкой. Принимаем оба варианта.
pub fn de_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumOrStr {
        Num(u64),
        Str(String),
    }
    match NumOrStr::deserialize(deserializer)? {
        NumOrStr::Num(n) => Ok(n),
        NumOrStr::Str(s) => s.parse().map_err(D::Error::custom),
    }
}

/// То же самое, но для `Option<u64>`.
pub fn de_opt_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumOrStr {
        Num(u64),
        Str(String),
        Null,
    }
    match Option::<NumOrStr>::deserialize(deserializer)? {
        None | Some(NumOrStr::Null) => Ok(None),
        Some(NumOrStr::Num(n)) => Ok(Some(n)),
        Some(NumOrStr::Str(s)) => s.parse().map(Some).map_err(D::Error::custom),
    }
}

/// Трек из поиска Яндекс Музыки. Храним только то, что нужно плееру и очереди.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YmTrackItem {
    pub id: u64,
    pub album_id: Option<u64>,
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<u64>,
    pub thumbnail: Option<String>,
}

impl YmTrackItem {
    /// Идентификатор трека в формате API (`track:album`).
    pub fn api_id(&self) -> String {
        match self.album_id {
            Some(album) => format!("{}:{}", self.id, album),
            None => self.id.to_string(),
        }
    }

    /// Человеческая ссылка на трек — пригодится для логов и будущего «открыть в браузере».
    pub fn web_url(&self) -> String {
        match self.album_id {
            Some(album) => format!("https://music.yandex.ru/album/{album}/track/{}", self.id),
            None => format!("https://music.yandex.ru/track/{}", self.id),
        }
    }
}

/// Плейлист пользователя (из списка).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YmPlaylist {
    pub kind: u32,
    pub title: String,
    pub track_count: u32,
}

/// Какая часть функциональности Яндекс Музыки показана сейчас.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum YmView {
    #[default]
    Search,
    Wave,
    Playlists,
    PlaylistTracks,
    Likes,
}

/// Продолжение волны (следующая партия).
#[derive(Debug, Clone)]
pub struct YmContinuation {
    pub batch_id: String,
}

// 👇 парсинг ответов

/// Обложка Яндекса приходит без схемы и с плейсхолдером `%%` вместо размера.
pub fn cover_url(uri: &str) -> String {
    let uri = uri.replace("%%", "400x400");
    if uri.starts_with("http://") || uri.starts_with("https://") {
        uri
    } else {
        format!("https://{uri}")
    }
}

#[derive(Debug, Deserialize)]
pub struct SearchResponse {
    pub result: Option<SearchResult>,
}

#[derive(Debug, Deserialize)]
pub struct SearchResult {
    pub tracks: Option<SearchBlock>,
}

#[derive(Debug, Deserialize)]
pub struct SearchBlock {
    #[serde(default)]
    pub results: Vec<RawTrack>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawTrack {
    #[serde(deserialize_with = "de_u64")]
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub artists: Vec<RawArtist>,
    #[serde(default)]
    pub albums: Vec<RawAlbum>,
    #[serde(default)]
    pub cover_uri: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RawArtist {
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawAlbum {
    #[serde(deserialize_with = "de_u64")]
    pub id: u64,
    #[serde(default)]
    pub cover_uri: Option<String>,
}

impl From<RawTrack> for YmTrackItem {
    fn from(track: RawTrack) -> Self {
        let artist = if track.artists.is_empty() {
            "Яндекс Музыка".to_string()
        } else {
            track
                .artists
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let album_id = track.albums.first().map(|album| album.id);
        let cover = track
            .cover_uri
            .or_else(|| track.albums.first().and_then(|album| album.cover_uri.clone()));
        Self {
            id: track.id,
            album_id,
            title: track.title,
            artist,
            duration_ms: track.duration_ms,
            thumbnail: cover.map(|uri| cover_url(&uri)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_track_and_builds_cover() {
        let raw = r#"{
            "id": 61429990,
            "title": "Miyagi",
            "durationMs": 136560,
            "artists": [{"name": "Terrell Matheny"}, {"name": "Lil Mighty"}],
            "albums": [{"id": 9580590, "coverUri": "avatars.yandex.net/get-music-content/1/2/%%"}],
            "coverUri": "avatars.yandex.net/get-music-content/1/2/%%"
        }"#;
        let raw: RawTrack = serde_json::from_str(raw).unwrap();
        let item = YmTrackItem::from(raw);
        assert_eq!(item.id, 61429990);
        assert_eq!(item.album_id, Some(9580590));
        assert_eq!(item.artist, "Terrell Matheny, Lil Mighty");
        assert_eq!(item.api_id(), "61429990:9580590");
        assert_eq!(
            item.thumbnail.as_deref(),
            Some("https://avatars.yandex.net/get-music-content/1/2/400x400")
        );
    }
}
