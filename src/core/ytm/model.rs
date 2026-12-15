use crate::core::{diagnostics::redact, types::YtTrackItem};
use url::Url;

#[derive(Clone, PartialEq, Eq)]
pub enum BrowseTarget {
    Home,
    Explore,
    Search(String),
    Browse {
        id: String,
        params: Option<String>,
    },
    Playlist(String),
    Video(String),
    Watch {
        video_id: String,
        playlist_id: Option<String>,
        params: Option<String>,
    },
    Wave,
    DataPlaylist(String),
    Library,
    Likes,
}

impl std::fmt::Debug for BrowseTarget {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Home => formatter.write_str("Home"),
            Self::Explore => formatter.write_str("Explore"),
            Self::Search(query) => formatter
                .debug_tuple("Search")
                .field(&redact(query))
                .finish(),
            Self::Browse { id, .. } => formatter.debug_tuple("Browse").field(id).finish(),
            Self::Playlist(id) => formatter.debug_tuple("Playlist").field(id).finish(),
            Self::Video(id) => formatter.debug_tuple("Video").field(id).finish(),
            Self::Watch { video_id, .. } => formatter.debug_tuple("Watch").field(video_id).finish(),
            Self::Wave => formatter.write_str("Wave"),
            Self::DataPlaylist(id) => formatter.debug_tuple("DataPlaylist").field(id).finish(),
            Self::Library => formatter.write_str("Library"),
            Self::Likes => formatter.write_str("Likes"),
        }
    }
}

impl BrowseTarget {
    pub fn from_input(input: &str) -> Result<Self, &'static str> {
        let input = input.trim();
        if input.is_empty() {
            return Err("Введи название или ссылку YouTube");
        }
        if !input.contains("://") && !input.starts_with("//") {
            return Ok(Self::Search(input.into()));
        }
        let invalid = "Нужна прямая ссылка YouTube на видео, альбом или плейлист";
        let url = Url::parse(input).map_err(|_| invalid)?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return Err(invalid);
        }
        let param = |name| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        let Some(host) = url.host_str() else {
            return Err(invalid);
        };
        let target = match (host, url.path()) {
            ("youtu.be", path) => Self::Video(path.trim_start_matches('/').into()),
            ("music.youtube.com" | "www.youtube.com" | "youtube.com" | "m.youtube.com", path) => {
                match path {
                    "/watch" => Self::Video(param("v").ok_or(invalid)?),
                    "/playlist" => Self::Playlist(param("list").ok_or(invalid)?),
                    path if path.starts_with("/browse/") => {
                        let id = &path[8..];
                        if let Some(list) = id.strip_prefix("VL") {
                            Self::Playlist(list.into())
                        } else if id.starts_with("MPRE") {
                            Self::Browse {
                                id: id.into(),
                                params: None,
                            }
                        } else {
                            return Err(invalid);
                        }
                    }
                    path if path.starts_with("/shorts/") => Self::Video(path[8..].into()),
                    _ => return Err(invalid),
                }
            }
            _ => return Err(invalid),
        };
        match &target {
            Self::Video(id) if valid_video_id(id) => Ok(target),
            Self::Browse { id, .. } | Self::Playlist(id) if valid_id(id) => Ok(target),
            _ => Err(invalid),
        }
    }

    pub fn needs_account(&self) -> bool {
        matches!(
            self,
            Self::Library | Self::Likes | Self::DataPlaylist(_) | Self::Wave
        )
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && valid_id(id)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Occurrence {
    Data(String),
    Music(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mutation {
    Create(String),
    Add {
        playlist: BrowseTarget,
        video_id: String,
    },
    Remove {
        playlist: BrowseTarget,
        video_id: String,
        occurrence: Occurrence,
    },
    Rate {
        video_id: String,
        liked: bool,
    },
}

#[derive(Clone)]
pub enum YtmItem {
    Track {
        video_id: String,
        item: YtTrackItem,
        radio: Option<BrowseTarget>,
        occurrence: Option<Occurrence>,
    },
    Collection {
        title: String,
        subtitle: String,
        thumbnail: Option<String>,
        target: BrowseTarget,
        editable: bool,
    },
}

impl std::fmt::Debug for YtmItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Track { item, .. } => formatter.debug_tuple("Track").field(item).finish(),
            Self::Collection { title, target, .. } => formatter
                .debug_struct("Collection")
                .field("title", &redact(title))
                .field("target", target)
                .finish_non_exhaustive(),
        }
    }
}

impl YtmItem {
    pub fn title(&self) -> &str {
        match self {
            Self::Track { item, .. } => &item.title,
            Self::Collection { title, .. } => title,
        }
    }

    pub fn subtitle(&self) -> &str {
        match self {
            Self::Track { item, .. } => &item.artist,
            Self::Collection { subtitle, .. } => subtitle,
        }
    }

    pub fn thumbnail_url(&self) -> Option<&str> {
        match self {
            Self::Track { item, .. } => item.thumbnail.as_deref(),
            Self::Collection { thumbnail, .. } => thumbnail.as_deref(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Continuation(pub String);

impl std::fmt::Debug for Continuation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Continuation([redacted])")
    }
}

#[derive(Clone, Debug)]
pub struct YtmShelf {
    pub title: String,
    pub items: Vec<YtmItem>,
    pub continuation: Option<Continuation>,
}

#[derive(Clone, Debug)]
pub struct MoodChip {
    pub label: String,
    pub target: BrowseTarget,
}

#[derive(Clone, Debug, Default)]
pub struct YtmPage {
    pub title: String,
    pub shelves: Vec<YtmShelf>,
    pub moods: Vec<MoodChip>,
    pub skipped_cards: usize,
}

#[derive(Clone, Debug, Default)]
pub struct YtmCapabilities {
    pub checking: bool,
    pub helper: bool,
    pub helper_version: Option<String>,
    pub helper_path: Option<std::path::PathBuf>,
    pub probe_error: Option<&'static str>,
    pub runtime: Option<String>,
    pub ejs: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum YtmShelfStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Empty,
    AccessDenied,
    Unauthorized,
    Forbidden,
    RateLimited,
    Network,
    CookiesExpired,
    Http(u16),
    ChangedSchema,
    Failed(String),
}

impl YtmShelfStatus {
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Idle | Self::Ready => None,
            Self::Loading => Some("Загрузка каталога…"),
            Self::Empty => Some("В этом разделе пока ничего нет"),
            Self::AccessDenied => Some("Раздел недоступен в гостевом режиме или в твоём регионе"),
            Self::Unauthorized => Some("YouTube требует вход (401). Войди снова"),
            Self::Forbidden => Some("YouTube отклонил запрос каталога (403)"),
            Self::RateLimited => Some("YouTube ограничил запросы каталога. Попробуй позже"),
            Self::Network => Some("Сервис YouTube не ответил. Проверь соединение"),
            Self::CookiesExpired => Some(super::session::COOKIE_EXPIRED),
            Self::Http(_) => Some("Сервис YouTube вернул ошибку. Повтори запрос"),
            Self::ChangedSchema => Some("YouTube Music изменил структуру ответа"),
            Self::Failed(message) => Some(message),
        }
    }
}

pub fn track(
    video_id: &str,
    title: String,
    artist: String,
    duration_ms: Option<u64>,
    thumbnail: Option<String>,
    radio: Option<BrowseTarget>,
) -> YtmItem {
    YtmItem::Track {
        video_id: video_id.into(),
        item: YtTrackItem {
            id: video_id.into(),
            webpage_url: format!("https://music.youtube.com/watch?v={video_id}"),
            title,
            artist,
            duration_ms,
            thumbnail,
        },
        radio,
        occurrence: None,
    }
}
