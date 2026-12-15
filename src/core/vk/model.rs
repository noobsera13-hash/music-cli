use crate::core::diagnostics::redact;
use crate::core::types::{TrackId, TrackMeta, TrackSource};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VkSection {
    #[default]
    MyAudio,
    Playlists,
    Recommendations,
    Search,
}

impl VkSection {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::MyAudio => "Моя музыка",
            Self::Playlists => "Плейлисты",
            Self::Recommendations => "Рекомендации",
            Self::Search => "Поиск",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VkUser {
    pub uid: i64,
    pub display_name: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VkTrackItem {
    pub owner_id: i64,
    pub audio_id: i64,
    pub access_key: Option<String>,
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<u64>,
    pub cover_url: Option<String>,
    /// Direct URL returned by the catalog when present; refreshed via `audio.getById` on play.
    #[serde(default)]
    pub stream_url: Option<String>,
    #[serde(default)]
    pub unavailable: bool,
}

impl std::fmt::Debug for VkTrackItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VkTrackItem")
            .field("owner_id", &self.owner_id)
            .field("audio_id", &self.audio_id)
            .field("title", &redact(&self.title))
            .field("unavailable", &self.unavailable)
            .finish_non_exhaustive()
    }
}

impl VkTrackItem {
    pub fn audio_key(&self) -> String {
        match self.access_key.as_deref().filter(|k| !k.is_empty()) {
            Some(key) => format!("{}_{}_{}", self.owner_id, self.audio_id, key),
            None => format!("{}_{}", self.owner_id, self.audio_id),
        }
    }

    pub fn track_id(&self) -> TrackId {
        vk_track_id(self.owner_id, self.audio_id)
    }

    pub fn to_track_meta(
        &self,
        url: String,
        ext: String,
        headers: Vec<(String, String)>,
    ) -> TrackMeta {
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
        let search_haystack = format!("{} {}", artist, title).to_lowercase();
        TrackMeta {
            id: self.track_id(),
            source: TrackSource::HttpVod {
                url,
                ext: ext.clone(),
                headers,
                cover_url: self.cover_url.clone(),
            },
            file_name: format!("vk_{}_{}.{}", self.owner_id, self.audio_id, ext),
            title,
            artist,
            album: "VK Музыка".into(),
            year: None,
            album_artist: None,
            track_number: None,
            disc_number: None,
            duration_ms: self.duration_ms,
            container: ext.to_uppercase(),
            codec: ext.to_uppercase(),
            sample_rate: None,
            channels: Some(2),
            bit_depth: None,
            bitrate_kbps: None,
            file_size: 0,
            mtime_secs: 0,
            first_seen_secs: 0,
            search_haystack,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VkPlaylist {
    pub owner_id: i64,
    pub playlist_id: i64,
    pub access_key: Option<String>,
    pub title: String,
    pub track_count: usize,
}

pub fn vk_track_id(owner_id: i64, audio_id: i64) -> TrackId {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("vk", owner_id, audio_id).hash(&mut hasher);
    hasher.finish()
}
