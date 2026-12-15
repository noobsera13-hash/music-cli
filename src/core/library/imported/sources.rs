use super::OriginalTrack;
use crate::core::diagnostics::redact;
use crate::core::library::playlists::{self, EntrySource};
use crate::core::library::sanitize_text;
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::time::Duration;
use url::Url;

const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TRACKS: usize = 10_000;
const SPOTIFY_CSV: &str = "Для полного списка экспортируй плейлист в CSV и импортируй файл.";

pub(super) struct Source {
    pub name: String,
    pub tracks: Vec<(OriginalTrack, Option<String>)>,
    pub note: Option<String>,
}

impl Source {
    fn new(name: String, tracks: Vec<OriginalTrack>) -> Self {
        Self {
            name,
            tracks: tracks.into_iter().map(|track| (track, None)).collect(),
            note: None,
        }
    }

    fn validate(mut self) -> Result<Self, String> {
        self.name = sanitize_text(&self.name);
        if self.name.is_empty() {
            self.name = "Импортированный плейлист".into();
        }
        if self.tracks.is_empty() {
            return Err("В источнике нет треков".into());
        }
        if self.tracks.len() > MAX_TRACKS {
            return Err(format!(
                "В одном импорте поддерживается до {MAX_TRACKS} треков"
            ));
        }
        self.tracks.iter_mut().for_each(|(track, _)| track.clean());
        Ok(self)
    }
}

pub(super) fn read(input: &str) -> Result<Source, String> {
    let source = if input.starts_with("spotify:")
        || input.contains("://")
        || input.starts_with("open.spotify.com/")
        || input.starts_with("deezer.com/")
        || input.starts_with("www.deezer.com/")
        || input.starts_with("music.apple.com/")
    {
        if let Some(link) = SpotifyLink::parse(input) {
            fetch_spotify(&link)?
        } else if let Some(link) = DeezerLink::parse(input) {
            fetch_deezer(&link)?
        } else if let Some(link) = AppleMusicLink::parse(input) {
            fetch_apple_music(&link)?
        } else {
            return Err(
                "Нужна ссылка Spotify, Deezer или Apple Music (плейлист/альбом/трек) либо путь к файлу"
                    .into(),
            );
        }
    } else {
        read_file(&crate::config::expand_user_path(input))?
    };
    source.validate()
}

fn read_file(path: &Path) -> Result<Source, String> {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if !matches!(
        extension.to_ascii_lowercase().as_str(),
        "m3u" | "m3u8" | "txt" | "csv" | "json"
    ) {
        return Err("Поддерживаются файлы M3U, M3U8, CSV, TXT и JSON".into());
    }
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Не удалось открыть файл · {}", redact(&error.to_string())))?;
    let text = read_text(file).map_err(|error| format!("Не удалось прочитать файл · {error}"))?;
    parse_file(path, &text)
}

fn read_text(source: impl Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    source
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Ошибка чтения данных")?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err("Источник превышает предел 8 МБ".into());
    }
    String::from_utf8(bytes).map_err(|_| "Ожидается текст в UTF-8".into())
}

fn parse_file(path: &Path, text: &str) -> Result<Source, String> {
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let text = text.trim_start_matches('\u{feff}');
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "m3u" | "m3u8" => m3u(path, text, name),
        "csv" => Ok(Source::new(name, csv_tracks(text)?)),
        "txt" => Ok(Source::new(
            name,
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(split_label)
                .collect(),
        )),
        "json" => parse_json(text, name),
        _ => Err("Неизвестный формат плейлиста".into()),
    }
}

fn split_label(label: &str) -> OriginalTrack {
    let (artist, title) = label.split_once(" - ").unwrap_or(("", label));
    OriginalTrack {
        title: title.trim().into(),
        artist: artist.trim().into(),
        ..OriginalTrack::default()
    }
}

fn m3u(path: &Path, text: &str, name: String) -> Result<Source, String> {
    let parsed = playlists::parse(path, text).map_err(|_| "Не удалось разобрать пути в M3U")?;
    let tracks = parsed
        .into_iter()
        .map(|entry| {
            let label = entry.title.as_deref().or_else(|| {
                if let EntrySource::Local(path) = &entry.source {
                    return path.file_stem().and_then(|name| name.to_str());
                }
                None
            });
            let mut track = label.map(split_label).unwrap_or_default();
            track.duration_ms = entry.duration_ms;
            let skip = match entry.source {
                EntrySource::Local(path) => {
                    track.path = Some(path);
                    None
                }
                EntrySource::Unsupported(_) if label.is_none() => {
                    Some("Неподдерживаемая запись M3U без названия в EXTINF".into())
                }
                EntrySource::Unsupported(_) => None,
            };
            (track, skip)
        })
        .collect();
    Ok(Source {
        name,
        tracks,
        note: None,
    })
}

fn csv_tracks(text: &str) -> Result<Vec<OriginalTrack>, String> {
    let first = text.lines().next().unwrap_or_default();
    // Exportify uses commas. Spreadsheet exports also commonly use semicolons or tabs.
    let mut best = None::<(
        usize,
        u8,
        usize,
        Option<usize>,
        Option<usize>,
        Option<usize>,
    )>;
    for delimiter in [b',', b';', b'\t'] {
        let Ok(headers) = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .from_reader(first.as_bytes())
            .headers()
            .cloned()
        else {
            continue;
        };
        let headers = headers
            .iter()
            .map(|header| {
                header
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric())
                    .map(|ch| ch.to_ascii_lowercase())
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        let find = |names: &[&str]| {
            headers
                .iter()
                .position(|header| names.contains(&header.as_str()))
        };
        let Some(title) = find(&[
            "trackname",
            "tracktitle",
            "songname",
            "title",
            "track",
            "name",
        ]) else {
            continue;
        };
        let artist = find(&[
            "artistnames",
            "artistname",
            "trackartist",
            "trackartists",
            "artist",
            "artists",
        ]);
        let album = find(&["albumname", "album", "albumtitle"]);
        let duration = find(&[
            "durationms",
            "trackdurationms",
            "lengthms",
            "durationmilliseconds",
            "duration",
        ]);
        let count = headers.len();
        if best.as_ref().is_none_or(|(fields, ..)| count > *fields) {
            best = Some((count, delimiter, title, artist, album, duration));
        }
    }
    let Some((_, delimiter, title, artist, album, duration)) = best else {
        return Err("В CSV нужен столбец Track Name или Title".into());
    };
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());
    reader
        .records()
        .map(|record| {
            let record =
                record.map_err(|error| format!("Ошибка CSV · {}", redact(&error.to_string())))?;
            let get = |idx: Option<usize>| idx.and_then(|idx| record.get(idx)).unwrap_or_default();
            Ok(OriginalTrack {
                title: get(Some(title)).into(),
                artist: get(artist).into(),
                album: get(album).into(),
                duration_ms: get(duration).parse::<u64>().ok(),
                path: None,
            })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonList {
    Tracks(Vec<JsonTrack>),
    Named {
        name: Option<String>,
        tracks: Vec<JsonTrack>,
    },
}

#[derive(Deserialize)]
struct JsonTrack {
    title: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    album: String,
    duration_ms: Option<u64>,
}

fn parse_json(text: &str, fallback: String) -> Result<Source, String> {
    let raw: JsonList = serde_json::from_str(text).map_err(
        |_| "Нужен массив треков JSON или объект с полем tracks. У каждого трека нужен title",
    )?;
    let (name, tracks) = match raw {
        JsonList::Tracks(tracks) => (fallback, tracks),
        JsonList::Named { name, tracks } => (name.unwrap_or(fallback), tracks),
    };
    Ok(Source::new(
        name,
        tracks
            .into_iter()
            .map(|track| OriginalTrack {
                title: track.title,
                artist: track.artist,
                album: track.album,
                duration_ms: track.duration_ms,
                path: None,
            })
            .collect(),
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpotifyKind {
    Playlist,
    Album,
    Track,
}

struct SpotifyLink {
    kind: SpotifyKind,
    id: String,
}

impl SpotifyLink {
    fn parse(input: &str) -> Option<Self> {
        let (kind, id) = if let Some(uri) = input.strip_prefix("spotify:") {
            let (kind, id) = uri.split_once(':')?;
            (kind.to_owned(), id.to_owned())
        } else {
            let url = if input.starts_with("open.spotify.com/") {
                Url::parse(&format!("https://{input}"))
            } else {
                Url::parse(input)
            }
            .ok()?;
            if !matches!(url.scheme(), "http" | "https")
                || url.host_str() != Some("open.spotify.com")
                || !url.username().is_empty()
                || url.password().is_some()
                || url.port().is_some()
            {
                return None;
            }
            let mut segments = url
                .path_segments()?
                .filter(|segment| !segment.is_empty())
                .peekable();
            if segments.peek().is_some_and(|s| s.starts_with("intl-")) {
                segments.next();
            }
            if segments.peek() == Some(&"embed") {
                segments.next();
            }
            let result = (segments.next()?.to_owned(), segments.next()?.to_owned());
            if segments.next().is_some() {
                return None;
            }
            result
        };
        let kind = match kind.as_str() {
            "playlist" => SpotifyKind::Playlist,
            "album" => SpotifyKind::Album,
            "track" => SpotifyKind::Track,
            _ => return None,
        };
        (id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
            .then_some(Self { kind, id })
    }

    fn kind_name(&self) -> &'static str {
        match self.kind {
            SpotifyKind::Playlist => "playlist",
            SpotifyKind::Album => "album",
            SpotifyKind::Track => "track",
        }
    }
}

fn fetch_spotify(link: &SpotifyLink) -> Result<Source, String> {
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(0)
        .user_agent("Mozilla/5.0")
        .build()
        .new_agent();
    let url = format!(
        "https://open.spotify.com/embed/{}/{}",
        link.kind_name(),
        link.id
    );
    let response = agent.get(&url).call().map_err(|error| match error {
        ureq::Error::StatusCode(code) => spotify_http_error(code),
        _ => format!("Не удалось связаться со Spotify. {SPOTIFY_CSV}"),
    })?;
    if !response.status().is_success() {
        return Err(spotify_http_error(response.status().as_u16()));
    }
    let html = read_text(response.into_body().into_reader())
        .map_err(|error| format!("Ошибка чтения Spotify · {error}. {SPOTIFY_CSV}"))?;
    parse_spotify(link, &html)
}

fn spotify_http_error(code: u16) -> String {
    match code {
        401 | 403 | 404 | 410 => format!(
            "Spotify не открыл этот список ({code}). Проверь ссылку и доступ. {SPOTIFY_CSV}"
        ),
        _ => format!("Spotify вернул HTTP {code}. {SPOTIFY_CSV}"),
    }
}

fn parse_spotify(link: &SpotifyLink, html: &str) -> Result<Source, String> {
    let invalid = || {
        format!(
            "Spotify не отдал список треков. Возможно, он закрыт или страница изменилась. {SPOTIFY_CSV}"
        )
    };
    let marker = html
        .find("id=\"__NEXT_DATA__\"")
        .or_else(|| html.find("id='__NEXT_DATA__'"))
        .ok_or_else(invalid)?;
    let (_, payload) = html[marker..].split_once('>').ok_or_else(invalid)?;
    let (payload, _) = payload.split_once("</script>").ok_or_else(invalid)?;
    let root: Value = serde_json::from_str(payload).map_err(|_| invalid())?;
    let entity = root
        .pointer("/props/pageProps/state/data/entity")
        .ok_or_else(invalid)?;
    if entity["type"]
        .as_str()
        .is_some_and(|kind| kind != link.kind_name())
        || entity["id"].as_str().is_some_and(|id| id != link.id)
    {
        return Err(invalid());
    }
    let name = field(entity, "title")
        .or_else(|| field(entity, "name"))
        .ok_or_else(invalid)?;
    let (tracks, note) = match link.kind {
        SpotifyKind::Track => (vec![spotify_track(entity, "")], None),
        SpotifyKind::Playlist | SpotifyKind::Album => {
            let list = entity["trackList"].as_array().ok_or_else(invalid)?;
            let album = if link.kind == SpotifyKind::Album {
                name
            } else {
                ""
            };
            let reported_total = entity["totalTracks"]
                .as_u64()
                .or_else(|| entity["trackListTotal"].as_u64());
            let note = if reported_total.is_some_and(|total| total > list.len() as u64)
                || list.len() >= 50 && reported_total.is_none()
            {
                Some(format!(
                    "В Spotify доступно {} записей. Список мог быть усечён. {SPOTIFY_CSV}",
                    list.len()
                ))
            } else {
                None
            };
            (
                list.iter()
                    .map(|value| spotify_track(value, album))
                    .collect(),
                note,
            )
        }
    };
    Ok(Source {
        name: name.into(),
        tracks,
        note,
    })
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str().filter(|text| !text.trim().is_empty())
}

fn spotify_track(value: &Value, album: &str) -> (OriginalTrack, Option<String>) {
    let title = field(value, "title").or_else(|| field(value, "name"));
    let artist = field(value, "subtitle")
        .map(str::to_owned)
        .or_else(|| {
            value["artists"].as_array().map(|artists| {
                artists
                    .iter()
                    .filter_map(|artist| field(artist, "name"))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
        })
        .unwrap_or_default();
    let skip = if value["entityType"]
        .as_str()
        .is_some_and(|kind| kind != "track")
    {
        Some("Запись Spotify не является музыкальным треком".into())
    } else if title.is_none() {
        Some("Spotify не показал название трека".into())
    } else {
        None
    };
    (
        OriginalTrack {
            title: title.unwrap_or_default().into(),
            artist,
            album: value
                .pointer("/album/name")
                .and_then(Value::as_str)
                .or_else(|| field(value, "album"))
                .unwrap_or(album)
                .into(),
            duration_ms: value["duration"].as_u64(),
            path: None,
        },
        skip,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeezerKind {
    Playlist,
    Album,
    Track,
}

struct DeezerLink {
    kind: DeezerKind,
    id: String,
}

impl DeezerLink {
    fn parse(input: &str) -> Option<Self> {
        let url = if input.starts_with("deezer.com/") || input.starts_with("www.deezer.com/") {
            Url::parse(&format!("https://{input}"))
        } else {
            Url::parse(input)
        }
        .ok()?;
        let host = url.host_str()?;
        if !matches!(url.scheme(), "http" | "https")
            || !matches!(host, "deezer.com" | "www.deezer.com")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return None;
        }
        let segments: Vec<&str> = url
            .path_segments()?
            .filter(|segment| !segment.is_empty())
            .collect();
        let (kind_str, id_str) = match segments.as_slice() {
            [kind, id] => (*kind, *id),
            [locale, kind, id]
                if locale.len() == 2 && locale.bytes().all(|b| b.is_ascii_alphabetic()) =>
            {
                (*kind, *id)
            }
            _ => return None,
        };
        let kind = match kind_str {
            "playlist" => DeezerKind::Playlist,
            "album" => DeezerKind::Album,
            "track" => DeezerKind::Track,
            _ => return None,
        };
        if id_str.is_empty() || id_str.len() > 20 || !id_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            kind,
            id: id_str.to_owned(),
        })
    }

    fn kind_name(&self) -> &'static str {
        match self.kind {
            DeezerKind::Playlist => "playlist",
            DeezerKind::Album => "album",
            DeezerKind::Track => "track",
        }
    }
}

fn fetch_deezer(link: &DeezerLink) -> Result<Source, String> {
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(2)
        .user_agent("term-player/0.5")
        .build()
        .new_agent();
    let url = format!("https://api.deezer.com/{}/{}", link.kind_name(), link.id);
    let response = agent.get(&url).call().map_err(|error| match error {
        ureq::Error::StatusCode(code) => format!("Deezer вернул HTTP {code}"),
        _ => "Не удалось связаться с Deezer".into(),
    })?;
    let body = read_text(response.into_body().into_reader())
        .map_err(|error| format!("Ошибка чтения Deezer · {error}"))?;
    let mut source = parse_deezer(link, &body)?;
    if link.kind == DeezerKind::Playlist {
        let root: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let mut next = root
            .pointer("/tracks/next")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut pages = 0usize;
        while let Some(next_url) = next {
            if pages >= 20 || source.tracks.len() >= MAX_TRACKS {
                break;
            }
            let Ok(parsed_next) = Url::parse(&next_url) else {
                break;
            };
            if parsed_next.scheme() != "https" || parsed_next.host_str() != Some("api.deezer.com") {
                break;
            }
            let Ok(resp) = agent.get(&next_url).call() else {
                break;
            };
            let Ok(page_text) = read_text(resp.into_body().into_reader()) else {
                break;
            };
            let Ok(page_json) = serde_json::from_str::<Value>(&page_text) else {
                break;
            };
            if let Some(items) = page_json["data"].as_array() {
                for item in items {
                    source.tracks.push(deezer_track(item, ""));
                }
            }
            next = page_json["next"].as_str().map(str::to_owned);
            pages += 1;
        }
    }
    Ok(source)
}

fn parse_deezer(link: &DeezerLink, body: &str) -> Result<Source, String> {
    let root: Value =
        serde_json::from_str(body).map_err(|_| "Deezer вернул некорректный JSON".to_string())?;
    if let Some(msg) = root.pointer("/error/message").and_then(Value::as_str) {
        return Err(format!("Deezer: {}", sanitize_text(msg)));
    }
    let name = field(&root, "title")
        .or_else(|| field(&root, "name"))
        .unwrap_or("Deezer")
        .to_owned();
    let tracks = match link.kind {
        DeezerKind::Track => vec![deezer_track(&root, "")],
        DeezerKind::Playlist | DeezerKind::Album => {
            let album_fallback = if link.kind == DeezerKind::Album {
                name.as_str()
            } else {
                ""
            };
            let list = root
                .pointer("/tracks/data")
                .and_then(Value::as_array)
                .ok_or_else(|| "Deezer не вернул список треков".to_string())?;
            list.iter()
                .map(|item| deezer_track(item, album_fallback))
                .collect()
        }
    };
    Ok(Source {
        name,
        tracks,
        note: None,
    })
}

fn deezer_track(value: &Value, album_fallback: &str) -> (OriginalTrack, Option<String>) {
    let title = field(value, "title").or_else(|| field(value, "title_short"));
    let artist = value
        .pointer("/artist/name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let album = value
        .pointer("/album/title")
        .and_then(Value::as_str)
        .unwrap_or(album_fallback)
        .to_owned();
    let duration_ms = value["duration"]
        .as_u64()
        .filter(|secs| *secs > 0)
        .map(|secs| secs.saturating_mul(1000));
    let skip = title
        .is_none()
        .then(|| "Deezer не указал название трека".to_string());
    (
        OriginalTrack {
            title: title.unwrap_or_default().to_owned(),
            artist,
            album,
            duration_ms,
            path: None,
        },
        skip,
    )
}

struct AppleMusicLink {
    url: String,
    is_album: bool,
}

impl AppleMusicLink {
    fn parse(input: &str) -> Option<Self> {
        let url = if input.starts_with("music.apple.com/") {
            Url::parse(&format!("https://{input}"))
        } else {
            Url::parse(input)
        }
        .ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str() != Some("music.apple.com")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return None;
        }
        let segments: Vec<&str> = url
            .path_segments()?
            .filter(|segment| !segment.is_empty())
            .collect();
        let is_album = segments.iter().any(|segment| *segment == "album");
        let is_playlist = segments.iter().any(|segment| *segment == "playlist");
        if !is_album && !is_playlist {
            return None;
        }
        Some(Self {
            url: url.to_string(),
            is_album,
        })
    }
}

fn fetch_apple_music(link: &AppleMusicLink) -> Result<Source, String> {
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(3)
        .user_agent("Mozilla/5.0")
        .build()
        .new_agent();
    let response = agent.get(&link.url).call().map_err(|error| match error {
        ureq::Error::StatusCode(code) => format!("Apple Music вернул HTTP {code}"),
        _ => "Не удалось связаться с Apple Music".into(),
    })?;
    let html = read_text(response.into_body().into_reader())
        .map_err(|error| format!("Ошибка чтения Apple Music · {error}"))?;
    parse_apple_music(&html, link.is_album)
}

fn parse_apple_music(html: &str, is_album: bool) -> Result<Source, String> {
    let mut rest = html;
    while let Some(pos) = rest.find("application/ld+json") {
        let after = &rest[pos..];
        let Some((_, body)) = after.split_once('>') else {
            break;
        };
        let Some((json_str, tail)) = body.split_once("</script>") else {
            break;
        };
        rest = tail;
        let Ok(root) = serde_json::from_str::<Value>(json_str.trim()) else {
            continue;
        };
        let Some(tracks_val) = root["track"].as_array() else {
            continue;
        };
        if tracks_val.is_empty() {
            continue;
        }
        let name = field(&root, "name").unwrap_or("Apple Music").to_owned();
        let album_fallback = if is_album { name.as_str() } else { "" };
        let default_artist = root
            .pointer("/byArtist/0/name")
            .or_else(|| root.pointer("/byArtist/name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let tracks = tracks_val
            .iter()
            .map(|item| {
                let title = field(item, "name");
                let artist = item
                    .pointer("/byArtist/0/name")
                    .or_else(|| item.pointer("/byArtist/name"))
                    .and_then(Value::as_str)
                    .unwrap_or(default_artist)
                    .to_owned();
                let album = item
                    .pointer("/inAlbum/name")
                    .and_then(Value::as_str)
                    .unwrap_or(album_fallback)
                    .to_owned();
                let duration_ms = item["duration"]
                    .as_str()
                    .and_then(parse_iso8601_duration_ms);
                let skip = title
                    .is_none()
                    .then(|| "Apple Music не указал название трека".to_string());
                (
                    OriginalTrack {
                        title: title.unwrap_or_default().to_owned(),
                        artist,
                        album,
                        duration_ms,
                        path: None,
                    },
                    skip,
                )
            })
            .collect();
        return Ok(Source {
            name,
            tracks,
            note: None,
        });
    }
    Err("Apple Music не отдал список треков (плейлист закрыт или страница изменилась)".into())
}

fn parse_iso8601_duration_ms(raw: &str) -> Option<u64> {
    let body = raw.strip_prefix("PT")?;
    let mut total_secs = 0u64;
    let mut num = 0u64;
    let mut any = false;
    for byte in body.bytes() {
        match byte {
            b'0'..=b'9' => {
                num = num
                    .saturating_mul(10)
                    .saturating_add(u64::from(byte - b'0'));
            }
            b'H' => {
                total_secs = total_secs.saturating_add(num.saturating_mul(3600));
                num = 0;
                any = true;
            }
            b'M' => {
                total_secs = total_secs.saturating_add(num.saturating_mul(60));
                num = 0;
                any = true;
            }
            b'S' => {
                total_secs = total_secs.saturating_add(num);
                num = 0;
                any = true;
            }
            _ => return None,
        }
    }
    any.then(|| total_secs.saturating_mul(1000))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::library::tests::TestLibrary;

    #[test]
    fn both_m3u_formats_parse_bom_relative_and_absolute_paths_and_extinf() {
        let fixture = TestLibrary::new();
        let music = fixture.file("music/Artist - Existing.flac", b"");
        let text = format!(
            "\u{feff}#EXTM3U\r\n#EXTINF:42.5,Artist - Title\r\n../music/Artist - Existing.flac\r\n#EXTINF:-1,Other\r\n{}\r\n#EXTINF:7,Song - From URL\r\nhttps://example.test/a.mp3\r\nftp://example.test/no-label\r\n",
            music.display()
        );
        for extension in ["m3u", "m3u8"] {
            let path = fixture.0.join(format!("lists/My list.{extension}"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let source = parse_file(&path, &text).unwrap().validate().unwrap();
            assert_eq!(source.name, "My list");
            assert_eq!(source.tracks[0].0.title, "Title");
            assert_eq!(source.tracks[0].0.artist, "Artist");
            assert_eq!(source.tracks[0].0.duration_ms, Some(42_500));
            assert_eq!(source.tracks[0].0.path.as_deref(), Some(music.as_path()));
            assert_eq!(source.tracks[1].0.path.as_deref(), Some(music.as_path()));
            assert_eq!(source.tracks[1].0.duration_ms, None);
            assert_eq!(source.tracks[2].0.title, "From URL");
            assert!(source.tracks[2].0.path.is_none());
            assert!(source.tracks[3].1.is_some());
        }
    }

    #[test]
    fn exportify_quotes_bom_and_alternative_headers() {
        let input = "\u{feff}Track URI,Track Name,Artist Name(s),Album Name,Duration (ms)\r\nspotify:track:test,\"Title, with comma\",\"А;Б\",\"Album \"\"Deluxe\"\"\",177321\r\n";
        let csv = parse_file(Path::new("Exportify.csv"), input)
            .unwrap()
            .validate()
            .unwrap();
        let track = &csv.tracks[0].0;
        assert_eq!(track.title, "Title, with comma");
        assert_eq!(track.artist, "А;Б");
        assert_eq!(track.album, "Album \"Deluxe\"");
        assert_eq!(track.duration_ms, Some(177321));

        let input = "Title;Artist;Album;duration_ms\nSong;Band;Record;7000";
        let csv = parse_file(Path::new("variant.CSV"), input)
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(csv.tracks[0].0.artist, "Band");
        assert_eq!(csv.tracks[0].0.duration_ms, Some(7000));
        assert!(parse_file(Path::new("bad.csv"), "artist,album\nA,B").is_err());
    }

    #[test]
    fn text_and_json_handle_optional_fields_and_names() {
        let source = parse_file(
            Path::new("Songs.txt"),
            "\u{feff}  Артист - Трек - Remix \n\n Solo \n",
        )
        .unwrap()
        .validate()
        .unwrap();
        assert_eq!(source.tracks[0].0.artist, "Артист");
        assert_eq!(source.tracks[0].0.title, "Трек - Remix");
        assert_eq!(source.tracks[1].0.title, "Solo");
        assert_eq!(source.tracks[1].0.artist, "");

        let path = Path::new("list.json");
        let source = parse_file(path, r#"{"name":"Mix","tracks":[{"title":"Song","artist":"Band","album":"Record","duration_ms":1000},{"title":"Another"}]}"#)
            .unwrap().validate().unwrap();
        assert_eq!(source.name, "Mix");
        assert_eq!(source.tracks[0].0.album, "Record");
        assert_eq!(source.tracks[1].0.duration_ms, None);
        let source = parse_file(path, r#"[{"title":"Solo"}]"#)
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(source.name, "list");
        assert!(parse_file(path, r#"{"tracks":[{"artist":"Band"}]}"#).is_err());
    }

    const PLAYLIST: &str = "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M";
    const ALBUM: &str = "https://open.spotify.com/intl-en/album/4aawyAB9vmqN3uQ7FjRGTy?si=test";
    const TRACK: &str = "https://open.spotify.com/track/11dFghVXANMlKmJXsNCbNl";

    #[test]
    fn spotify_embed_fixtures_cover_playlist_album_track_and_unavailable() {
        let playlist = SpotifyLink::parse(PLAYLIST).unwrap();
        let source = parse_spotify(
            &playlist,
            include_str!("../../../../tests/fixtures/spotify/playlist.html"),
        )
        .unwrap()
        .validate()
        .unwrap();
        assert_eq!(source.tracks[0].0.artist, "Bad Bunny");
        assert_eq!(source.tracks[0].0.duration_ms, Some(237_117));
        assert!(
            source.tracks[1]
                .1
                .as_ref()
                .unwrap()
                .contains("музыкальным треком")
        );
        assert!(source.note.unwrap().contains("CSV"));

        let album = SpotifyLink::parse(ALBUM).unwrap();
        let html = include_str!("../../../../tests/fixtures/spotify/album.html");
        let source = parse_spotify(&album, html).unwrap().validate().unwrap();
        assert_eq!(source.tracks[0].0.album, "Global Warming");
        assert_eq!(source.tracks[0].0.duration_ms, Some(85_400));
        assert!(source.note.is_none());
        assert!(parse_spotify(&playlist, html).is_err());

        let track = SpotifyLink::parse(TRACK).unwrap();
        let source = parse_spotify(
            &track,
            include_str!("../../../../tests/fixtures/spotify/track.html"),
        )
        .unwrap()
        .validate()
        .unwrap();
        assert_eq!(source.tracks.len(), 1);
        assert_eq!(source.tracks[0].0.artist, "Carly Rae Jepsen");
        assert_eq!(source.tracks[0].0.title, "Cut To The Feeling");

        let error = parse_spotify(
            &playlist,
            include_str!("../../../../tests/fixtures/spotify/unavailable.html"),
        )
        .err()
        .unwrap();
        assert!(error.contains("CSV"));
        assert!(spotify_http_error(403).contains("403"));
        assert!(spotify_http_error(429).contains("CSV"));
        assert!(
            SpotifyLink::parse(
                "https://open.spotify.com.example.test/playlist/37i9dQZF1DXcBWIGoYBM5M"
            )
            .is_none()
        );
        assert!(
            SpotifyLink::parse("https://user@open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M")
                .is_none()
        );
        assert!(SpotifyLink::parse("spotify:playlist:../../secret").is_none());
    }

    #[test]
    fn deezer_links_and_json_parse_playlist_album_and_track() {
        let playlist =
            DeezerLink::parse("https://www.deezer.com/ru/playlist/908622995?utm_source=test")
                .unwrap();
        assert_eq!(playlist.kind_name(), "playlist");
        assert_eq!(playlist.id, "908622995");
        assert!(DeezerLink::parse("https://deezer.com.evil.test/playlist/123").is_none());
        assert!(DeezerLink::parse("https://deezer.com/playlist/not-numeric").is_none());

        let json = r#"{
            "title": "Chill Hits",
            "tracks": {
                "data": [
                    {"title": "Midnight City", "duration": 243, "artist": {"name": "M83"}, "album": {"title": "Hurry Up"}},
                    {"title": "Resonance", "duration": 212, "artist": {"name": "HOME"}}
                ]
            }
        }"#;
        let source = parse_deezer(&playlist, json).unwrap().validate().unwrap();
        assert_eq!(source.name, "Chill Hits");
        assert_eq!(source.tracks.len(), 2);
        assert_eq!(source.tracks[0].0.artist, "M83");
        assert_eq!(source.tracks[0].0.album, "Hurry Up");
        assert_eq!(source.tracks[0].0.duration_ms, Some(243_000));
        assert_eq!(source.tracks[1].0.title, "Resonance");

        let track = DeezerLink::parse("deezer.com/track/3135556").unwrap();
        let track_json =
            r#"{"title":"Harder, Better","duration":224,"artist":{"name":"Daft Punk"}}"#;
        let source = parse_deezer(&track, track_json)
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(source.tracks.len(), 1);
        assert_eq!(source.tracks[0].0.artist, "Daft Punk");
    }

    #[test]
    fn apple_music_links_and_json_ld_parse_playlist_and_album() {
        let link =
            AppleMusicLink::parse("https://music.apple.com/us/playlist/synthwave/pl.u-1234567890")
                .unwrap();
        assert!(!link.is_album);
        assert!(AppleMusicLink::parse("https://evil.music.apple.com/us/playlist/x").is_none());

        let html = r#"<html><head><script type="application/ld+json">{
            "@type": "MusicPlaylist",
            "name": "Night Drive",
            "track": [
                {"name": "Turbo Killer", "duration": "PT3M28S", "byArtist": [{"name": "Carpenter Brut"}], "inAlbum": {"name": "Trilogy"}},
                {"name": "Tech Noir", "duration": "PT4M57S", "byArtist": {"name": "GUNSHIP"}}
            ]
        }</script></head></html>"#;
        let source = parse_apple_music(html, false).unwrap().validate().unwrap();
        assert_eq!(source.name, "Night Drive");
        assert_eq!(source.tracks.len(), 2);
        assert_eq!(source.tracks[0].0.artist, "Carpenter Brut");
        assert_eq!(source.tracks[0].0.album, "Trilogy");
        assert_eq!(source.tracks[0].0.duration_ms, Some(208_000));
        assert_eq!(source.tracks[1].0.artist, "GUNSHIP");
        assert_eq!(source.tracks[1].0.duration_ms, Some(297_000));
    }

    #[test]
    #[ignore = "uses the live public Spotify endpoints"]
    fn spotify_public_endpoints() {
        for input in [PLAYLIST, ALBUM, TRACK] {
            let source = read(input).unwrap();
            assert!(!source.tracks[0].0.title.is_empty());
            println!("{}: {} записей", source.name, source.tracks.len());
        }
        let error = read("spotify:playlist:0000000000000000000000")
            .err()
            .unwrap();
        assert!(error.contains("CSV"));
    }
}
