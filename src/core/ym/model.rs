use crate::core::diagnostics::redact;
use crate::core::types::{TrackId, TrackMeta, TrackSource};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum YmSection {
    #[default]
    Wave,
    Likes,
    Playlists,
    Search,
}

impl YmSection {
    pub const ALL: [Self; 4] = [Self::Wave, Self::Likes, Self::Playlists, Self::Search];

    pub fn index(self) -> usize {
        match self {
            Self::Wave => 0,
            Self::Likes => 1,
            Self::Playlists => 2,
            Self::Search => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wave => "Моя волна",
            Self::Likes => "Лайки",
            Self::Playlists => "Плейлисты",
            Self::Search => "Поиск",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct YmAccountInfo {
    pub uid: u64,
    pub login: String,
    pub display_name: String,
    pub has_plus: bool,
}

impl std::fmt::Debug for YmAccountInfo {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("YmAccountInfo")
            .field("uid", &self.uid)
            .field("has_plus", &self.has_plus)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct YmTrackItem {
    pub id: u64,
    pub album_id: Option<u64>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub cover_url: Option<String>,
    pub available: bool,
    #[serde(default)]
    pub kind: Option<String>,
}

impl std::fmt::Debug for YmTrackItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("YmTrackItem")
            .field("id", &self.id)
            .field("title", &redact(&self.title))
            .field("duration_ms", &self.duration_ms)
            .finish_non_exhaustive()
    }
}

impl YmTrackItem {
    pub fn is_music(&self) -> bool {
        self.kind
            .as_deref()
            .is_none_or(|kind| matches!(kind, "track" | "music"))
    }

    pub fn api_id(&self) -> String {
        match self.album_id {
            Some(album_id) => format!("{}:{album_id}", self.id),
            None => self.id.to_string(),
        }
    }

    pub fn track_id(&self) -> TrackId {
        let mut hasher = DefaultHasher::new();
        "ym:".hash(&mut hasher);
        self.id.hash(&mut hasher);
        self.album_id.hash(&mut hasher);
        hasher.finish()
    }

    pub fn to_meta(
        &self,
        url: String,
        ext: String,
        codec: String,
        bitrate_kbps: Option<u32>,
    ) -> TrackMeta {
        let haystack = format!("{} {} {}", self.title, self.artist, self.album).to_lowercase();
        TrackMeta {
            id: self.track_id(),
            source: TrackSource::HttpVod {
                url,
                ext: ext.clone(),
                headers: Vec::new(),
                cover_url: self.cover_url.clone(),
            },
            file_name: format!("ym-{}.{ext}", self.id),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: if self.album.is_empty() {
                "Яндекс Музыка".to_string()
            } else {
                self.album.clone()
            },
            year: None,
            album_artist: None,
            track_number: None,
            disc_number: None,
            duration_ms: self.duration_ms,
            container: ext,
            codec,
            sample_rate: None,
            channels: None,
            bit_depth: None,
            bitrate_kbps,
            file_size: 0,
            mtime_secs: 0,
            first_seen_secs: 0,
            search_haystack: haystack,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YmPlaylist {
    pub kind: u32,
    pub title: String,
    pub track_count: u32,
}

#[derive(Clone, Deserialize)]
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

impl std::fmt::Debug for DeviceCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DeviceCode")
            .field("user_code", &self.user_code)
            .field("interval", &self.interval)
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

fn default_interval() -> u64 {
    5
}

fn default_expiry() -> u64 {
    300
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawTrack {
    #[serde(deserialize_with = "de_u64")]
    pub id: u64,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default = "default_true")]
    pub available: bool,
    #[serde(default)]
    pub artists: Vec<RawArtist>,
    #[serde(default)]
    pub albums: Vec<RawAlbum>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawArtist {
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawAlbum {
    #[serde(default, deserialize_with = "de_opt_u64")]
    pub id: Option<u64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub cover_uri: Option<String>,
}

impl From<RawTrack> for YmTrackItem {
    fn from(raw: RawTrack) -> Self {
        let mut title = raw.title.unwrap_or_else(|| "Без названия".to_string());
        if let Some(version) = raw
            .version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            title = format!("{title} ({version})");
        }
        let artist = raw
            .artists
            .into_iter()
            .filter_map(|a| a.name)
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let first_album = raw.albums.into_iter().next();
        let album_id = first_album.as_ref().and_then(|a| a.id);
        let album = first_album
            .as_ref()
            .and_then(|a| a.title.clone())
            .unwrap_or_default();
        let cover_uri = raw
            .cover_uri
            .or_else(|| first_album.and_then(|a| a.cover_uri));
        let cover_url = cover_uri.and_then(|uri| format_cover_url(&uri));
        Self {
            id: raw.id,
            album_id,
            title,
            artist: if artist.is_empty() {
                "Неизвестный исполнитель".to_string()
            } else {
                artist
            },
            album,
            duration_ms: raw.duration_ms,
            cover_url,
            available: raw.available,
            kind: raw.kind,
        }
    }
}

pub(crate) fn format_cover_url(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let sized = trimmed.replace("%%", "400x400");
    if sized.starts_with("http://") || sized.starts_with("https://") {
        Some(sized)
    } else {
        Some(format!("https://{}", sized.trim_start_matches('/')))
    }
}

pub(crate) fn de_u64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    struct Visitor;
    impl serde::de::Visitor<'_> for Visitor {
        type Value = u64;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("u64 or numeric string")
        }
        fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<u64, E> {
            Ok(value)
        }
        fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<u64, E> {
            u64::try_from(value).map_err(E::custom)
        }
        fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<u64, E> {
            value
                .split(':')
                .next()
                .unwrap_or(value)
                .trim()
                .parse::<u64>()
                .map_err(E::custom)
        }
    }
    deserializer.deserialize_any(Visitor)
}

pub(crate) fn de_opt_u64<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    struct Visitor;
    impl serde::de::Visitor<'_> for Visitor {
        type Value = Option<u64>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("optional u64 or numeric string")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
            Ok(Some(value))
        }
        fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
            Ok(u64::try_from(value).ok())
        }
        fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
            Ok(value.trim().parse::<u64>().ok())
        }
    }
    deserializer.deserialize_any(Visitor)
}
