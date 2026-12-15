mod sources;

use super::{inspect_file, is_supported_audio, regular_file, sanitize_text};
use crate::config::{atomic_write, lock_atomic_write};
use crate::core::diagnostics::redact;
use crate::core::stream::youtube::CancelOnDrop;
use crate::core::types::{TrackMeta, TrackSource, YtTrackItem};
use crate::core::ytm::{
    innertube::{self, MusicApi},
    model::{BrowseTarget, YtmItem, YtmShelfStatus, valid_video_id},
};
use crossbeam_channel::{Receiver, bounded};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_STORE_BYTES: u64 = 32 * 1024 * 1024;
const VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct OriginalTrack {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub path: Option<PathBuf>,
}

impl OriginalTrack {
    pub fn clean(&mut self) {
        self.title = sanitize_text(&self.title);
        self.artist = sanitize_text(&self.artist);
        self.album = sanitize_text(&self.album);
        self.duration_ms = self.duration_ms.filter(|&ms| ms > 0);
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum Resolution {
    Local(PathBuf),
    YouTube(YtTrackItem),
    Yandex(crate::core::ym::model::YmTrackItem),
    SoundCloud(crate::core::sc::model::ScTrackItem),
    Spotify(crate::core::spotify::SpTrack),
    Vk(crate::core::vk::model::VkTrackItem),
    Missed(String),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ImportedEntry {
    pub original: OriginalTrack,
    pub resolution: Resolution,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ImportedPlaylist {
    pub name: String,
    pub entries: Vec<ImportedEntry>,
    #[serde(default)]
    pub note: Option<String>,
}

impl ImportedPlaylist {
    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for entry in &self.entries {
            counts.record(&entry.resolution);
        }
        counts
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub local: usize,
    pub youtube: usize,
    pub missed: usize,
    pub remote: usize,
}

impl Counts {
    fn record(&mut self, resolution: &Resolution) {
        match resolution {
            Resolution::Local(_) => self.local += 1,
            Resolution::YouTube(_) => self.youtube += 1,
            Resolution::Yandex(_)
            | Resolution::SoundCloud(_)
            | Resolution::Spotify(_)
            | Resolution::Vk(_) => self.remote += 1,
            Resolution::Missed(_) => self.missed += 1,
        }
    }

    pub fn total(self) -> usize {
        self.local + self.youtube + self.missed + self.remote
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Store {
    version: u32,
    pub playlists: Vec<ImportedPlaylist>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: VERSION,
            playlists: Vec::new(),
        }
    }
}

impl Store {
    pub fn load(path: &Path) -> io::Result<Self> {
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(MAX_STORE_BYTES + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_STORE_BYTES {
            return Err(io::Error::other("Файл плейлистов слишком большой"));
        }
        let store: Self = serde_json::from_slice(&data)?;
        if store.version > VERSION {
            return Err(io::Error::other(
                "Нужна новая версия плеера для чтения плейлистов",
            ));
        }
        Ok(store)
    }

    pub fn add_track(path: &Path, name: &str, entry: ImportedEntry) -> io::Result<Self> {
        let _lock = lock_atomic_write(path)?;
        let mut store = Self::load(path)?;
        if let Some(playlist) = store
            .playlists
            .iter_mut()
            .find(|playlist| playlist.name == name)
        {
            playlist.entries.push(entry);
        } else {
            store.playlists.push(ImportedPlaylist {
                name: name.into(),
                entries: vec![entry],
                note: None,
            });
        }
        store.save(path)?;
        Ok(store)
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err(io::Error::other(
                "Достигнут предел размера файла плейлистов",
            ));
        }
        atomic_write(path, &bytes)
    }

    fn append(
        path: &Path,
        playlist: ImportedPlaylist,
        cancelled: &AtomicBool,
    ) -> io::Result<Option<Self>> {
        let _lock = lock_atomic_write(path)?;
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        // Reload under the lock so imports from two player instances cannot overwrite each other.
        let mut store = Self::load(path)?;
        store.version = VERSION;
        store.playlists.push(playlist);
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        store.save(path)?;
        Ok(Some(store))
    }
}

#[derive(Clone, Default)]
pub struct Progress {
    pub name: String,
    pub total: usize,
    pub counts: Counts,
}

pub enum Outcome {
    Saved(Store),
    Cancelled,
    Failed(String),
}

pub struct ImportJob {
    pub result: Receiver<Outcome>,
    pub progress: Arc<Mutex<Progress>>,
    cancel: CancelOnDrop,
}

impl ImportJob {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

pub fn spawn(input: String, local: Vec<TrackMeta>, path: PathBuf) -> io::Result<ImportJob> {
    let (sender, result) = bounded(1);
    let cancel = CancelOnDrop::default();
    let flag = cancel.flag();
    let progress = Arc::new(Mutex::new(Progress::default()));
    let feedback = Arc::clone(&progress);
    std::thread::Builder::new()
        .name("playlist-import".into())
        .spawn(move || {
            let outcome = run(&input, &local, &path, &flag, &feedback);
            let _ = sender.send(outcome);
        })?;
    Ok(ImportJob {
        result,
        progress,
        cancel,
    })
}

fn run(
    input: &str,
    local: &[TrackMeta],
    path: &Path,
    cancelled: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Outcome {
    let source = sources::read(input);
    if cancelled.load(Ordering::Acquire) {
        return Outcome::Cancelled;
    }
    let source = match source {
        Ok(source) => source,
        Err(message) => return Outcome::Failed(message),
    };
    *progress.lock().unwrap() = Progress {
        name: source.name.clone(),
        total: source.tracks.len(),
        ..Progress::default()
    };

    let index = LocalMatches::new(local);
    let agent = innertube::agent();
    let api = MusicApi::new(&agent, None, cancelled);
    let mut previous_search = None::<Instant>;
    let mut limited = false;
    let mut searched = HashMap::<_, Resolution>::new();
    let mut entries = Vec::with_capacity(source.tracks.len());
    for (original, skip) in source.tracks {
        if cancelled.load(Ordering::Acquire) {
            return Outcome::Cancelled;
        }
        let resolution = resolve(&original, skip, &index, |track| {
            let query = format!("{} {}", track.artist, track.title)
                .trim()
                .to_owned();
            let key = (query.clone(), track.duration_ms);
            if let Some(resolution) = searched.get(&key) {
                return Some(resolution.clone());
            }
            if limited {
                return Some(search_failure(&YtmShelfStatus::RateLimited));
            }
            if let Some(previous) = previous_search {
                while previous.elapsed() < Duration::from_millis(350) {
                    if cancelled.load(Ordering::Acquire) {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
            previous_search = Some(Instant::now());
            let response = api.page(&BrowseTarget::Search(query), None);
            limited = matches!(response, Err(YtmShelfStatus::RateLimited));
            let result = ytm_resolution(track, response);
            searched.insert(key, result.clone());
            Some(result)
        });
        let Some(resolution) = resolution else {
            return Outcome::Cancelled;
        };
        progress.lock().unwrap().counts.record(&resolution);
        entries.push(ImportedEntry {
            original,
            resolution,
        });
    }
    let playlist = ImportedPlaylist {
        name: source.name,
        entries,
        note: source.note,
    };
    match Store::append(path, playlist, cancelled) {
        Ok(Some(store)) => Outcome::Saved(store),
        Ok(None) => Outcome::Cancelled,
        Err(error) => Outcome::Failed(format!(
            "Не удалось сохранить плейлист · {}",
            redact(&error.to_string())
        )),
    }
}

fn normalized(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn primary_artist(text: &str) -> String {
    normalized(text.split([',', ';']).next().unwrap_or(text))
}

fn artist_score(expected: &str, actual: &str) -> Option<i32> {
    let artist = normalized(expected);
    if artist.is_empty() {
        return Some(0);
    }
    if artist == normalized(actual) {
        return Some(30);
    }
    let primary = primary_artist(expected);
    (!primary.is_empty() && primary == primary_artist(actual)).then_some(20)
}

struct LocalMatches<'a> {
    by_title: HashMap<String, Vec<(&'a TrackMeta, &'a Path)>>,
}

impl<'a> LocalMatches<'a> {
    fn new(local: &'a [TrackMeta]) -> Self {
        let mut by_title = HashMap::<_, Vec<_>>::new();
        for track in local {
            if let TrackSource::Local(path) = &track.source {
                by_title
                    .entry(normalized(&track.title))
                    .or_default()
                    .push((track, path.as_path()));
            }
        }
        Self { by_title }
    }

    fn find(&self, track: &OriginalTrack) -> Option<PathBuf> {
        if let Some(path) = &track.path
            && path.is_absolute()
            && is_supported_audio(path)
            && regular_file(path)
        {
            return Some(path.clone());
        }

        let title = normalized(&track.title);
        if title.is_empty() {
            return None;
        }
        let artist_missing = normalized(&track.artist).is_empty();
        let candidates = self.by_title.get(&title)?;
        let album = normalized(&track.album);
        let mut best = None::<((i32, bool, u64), &TrackMeta, &Path)>;
        let mut ambiguous = false;
        for &(candidate, path) in candidates {
            let Some(artist) = artist_score(&track.artist, &candidate.artist) else {
                continue;
            };
            let album_match = !album.is_empty() && album == normalized(&candidate.album);
            let score = (artist, album_match, candidate.quality_score());
            if !regular_file(path) {
                continue;
            }
            if let Some((previous, previous_track, _)) = best {
                if artist_missing
                    && album_match == previous.1
                    && normalized(&previous_track.artist) != normalized(&candidate.artist)
                {
                    ambiguous = true;
                } else if album_match && !previous.1 {
                    ambiguous = false;
                }
                if score <= previous {
                    continue;
                }
            }
            best = Some((score, candidate, path));
        }
        best.filter(|_| !ambiguous)
            .map(|(_, _, path)| path.to_path_buf())
    }
}

fn resolve(
    track: &OriginalTrack,
    skip: Option<String>,
    local: &LocalMatches<'_>,
    search: impl FnOnce(&OriginalTrack) -> Option<Resolution>,
) -> Option<Resolution> {
    if let Some(reason) = skip {
        return Some(Resolution::Missed(reason));
    }
    if let Some(path) = local.find(track) {
        return Some(Resolution::Local(path));
    }
    if track.title.is_empty() {
        return Some(Resolution::Missed(
            "Локальный файл не найден, название трека отсутствует".into(),
        ));
    }
    search(track)
}

fn ytm_score(track: &OriginalTrack, candidate: &YtTrackItem) -> Option<i32> {
    let title = normalized(&track.title);
    if title.is_empty() || title != normalized(&candidate.title) || !valid_video_id(&candidate.id) {
        return None;
    }
    let artist = artist_score(&track.artist, &candidate.artist)?;
    let duration = match (track.duration_ms, candidate.duration_ms) {
        (Some(expected), Some(actual)) => {
            let difference = expected.abs_diff(actual);
            if difference > (expected / 10).clamp(10_000, 30_000) {
                return None;
            }
            31 - (difference / 1000) as i32
        }
        _ => 0,
    };
    Some(artist + duration)
}

fn ytm_resolution(
    track: &OriginalTrack,
    response: Result<crate::core::ytm::model::YtmPage, YtmShelfStatus>,
) -> Resolution {
    let mut best = None;
    let mut best_score = i32::MIN;
    match response {
        Ok(page) => {
            for item in page.shelves.into_iter().flat_map(|shelf| shelf.items) {
                if let YtmItem::Track { item, .. } = item
                    && let Some(score) = ytm_score(track, &item)
                    && score > best_score
                {
                    best_score = score;
                    best = Some(item);
                }
            }
        }
        Err(YtmShelfStatus::Empty) => {}
        Err(status) => return search_failure(&status),
    }
    best.map(Resolution::YouTube)
        .unwrap_or_else(|| Resolution::Missed("Не найден локально и в YouTube Music".into()))
}

fn search_failure(status: &YtmShelfStatus) -> Resolution {
    let message = status.message().unwrap_or("YouTube Music недоступен");
    Resolution::Missed(format!("Ошибка поиска · {}", redact(message)))
}

pub fn local_metadata(path: &Path) -> Option<TrackMeta> {
    is_supported_audio(path)
        .then(|| inspect_file(path, &HashMap::new()))
        .flatten()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::library::tests::TestLibrary;
    use crate::core::ytm::model::{YtmPage, YtmShelf, track};

    fn original(artist: &str, title: &str) -> OriginalTrack {
        OriginalTrack {
            artist: artist.into(),
            title: title.into(),
            album: "My Album".into(),
            duration_ms: Some(180_000),
            path: None,
        }
    }

    #[test]
    fn local_path_precedes_normalized_tags_and_title_only_avoids_ambiguity() {
        let fixture = TestLibrary::new();
        let by_name = fixture.track("Queen - Under Pressure.flac");
        let by_path = fixture.file("another/track.opus", b"");
        let other_artist = fixture.track("Covers - Under Pressure.mp3");
        let items = [by_name.clone(), other_artist];
        let index = LocalMatches::new(&items);
        let query = original("  QUEEN ", "Under... PrEsSuRe");
        let resolution =
            resolve(&query, None, &index, |_| panic!("unexpected YTM request")).unwrap();
        assert!(
            matches!(resolution, Resolution::Local(path) if by_name.source == TrackSource::Local(path.clone()))
        );
        let query = OriginalTrack {
            path: Some(by_path.clone()),
            ..query
        };
        let resolution =
            resolve(&query, None, &index, |_| panic!("unexpected YTM request")).unwrap();
        assert!(matches!(resolution, Resolution::Local(path) if by_path == path));
        assert!(index.find(&original("", "Under Pressure")).is_none());
    }

    #[test]
    fn youtube_match_checks_artist_title_and_duration_and_keeps_miss_reasons() {
        let original = original("Artist, Guest", "Song!");
        let candidate = |video: &str, title: &str, artist: &str, duration| {
            track(video, title.into(), artist.into(), duration, None, None)
        };
        let fake = candidate("ExampleId00", "Song", "Different artist", Some(180_000));
        let wrong_title = candidate("ExampleId01", "A different song", "Artist", Some(180_000));
        let wrong_duration = candidate("ExampleId02", "Song", "Artist", Some(240_000));
        let unstamped = candidate("ExampleId03", "Song", "Artist", None);
        let close = candidate("ExampleId04", "Song", "Artist", Some(180_550));
        let page = YtmPage {
            shelves: vec![YtmShelf {
                title: "Songs".into(),
                items: vec![fake, wrong_title, wrong_duration, unstamped, close],
                continuation: None,
            }],
            ..YtmPage::default()
        };
        assert!(
            matches!(ytm_resolution(&original, Ok(page)), Resolution::YouTube(item) if item.id == "ExampleId04")
        );
        assert!(
            matches!(ytm_resolution(&original, Err(YtmShelfStatus::Empty)), Resolution::Missed(message) if message.contains("Не найден"))
        );
        assert!(
            matches!(ytm_resolution(&original, Err(YtmShelfStatus::RateLimited)), Resolution::Missed(message) if message.contains("Ошибка поиска") && message.contains("ограничил"))
        );
        let preserved = resolve(
            &original,
            Some("Пропуск источника".into()),
            &LocalMatches::new(&[]),
            |_| panic!("unexpected search"),
        )
        .unwrap();
        assert!(matches!(preserved, Resolution::Missed(reason) if reason == "Пропуск источника"));
    }

    fn playlist(name: &str, track: &Path) -> ImportedPlaylist {
        let YtmItem::Track { item, .. } = track_example() else {
            unreachable!()
        };
        ImportedPlaylist {
            name: name.into(),
            entries: vec![
                ImportedEntry {
                    original: original("A", "B"),
                    resolution: Resolution::Local(track.to_path_buf()),
                },
                ImportedEntry {
                    original: original("Artist", "Song"),
                    resolution: Resolution::YouTube(item),
                },
                ImportedEntry {
                    original: original("Original", "Not found"),
                    resolution: Resolution::Missed("Нет совпадения".into()),
                },
            ],
            note: Some("Примечание источника".into()),
        }
    }

    fn track_example() -> YtmItem {
        track(
            "ExampleId01",
            "Song".into(),
            "Artist".into(),
            Some(180_200),
            None,
            None,
        )
    }

    #[test]
    fn playlist_store_round_trips_and_appends_atomically_across_instances() {
        let fixture = TestLibrary::new();
        let local = fixture.file("Аудио.flac", b"");
        let path = fixture.0.join("app/playlist-store.json");
        assert!(Store::load(&path).unwrap().playlists.is_empty());
        std::thread::scope(|scope| {
            for name in ["Первая подборка", "Вторая подборка"] {
                let (path, local) = (&path, &local);
                scope.spawn(move || {
                    Store::append(path, playlist(name, local), &AtomicBool::new(false)).unwrap();
                });
            }
        });
        let result = Store::load(&path).unwrap();
        assert_eq!(result.playlists.len(), 2);
        for playlist in result.playlists {
            assert_eq!(
                playlist.counts(),
                Counts {
                    local: 1,
                    youtube: 1,
                    missed: 1,
                    remote: 0,
                }
            );
            assert!(
                matches!(&playlist.entries[0].resolution, Resolution::Local(saved) if saved == &local)
            );
            assert!(
                matches!(&playlist.entries[1].resolution, Resolution::YouTube(item) if item.id == "ExampleId01")
            );
            assert!(
                matches!(&playlist.entries[2].resolution, Resolution::Missed(reason) if reason == "Нет совпадения")
            );
            assert_eq!(playlist.entries[2].original.album, "My Album");
        }
        let before = std::fs::read(&path).unwrap();
        assert!(
            Store::append(&path, playlist("Cancelled", &local), &AtomicBool::new(true))
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(path.parent().unwrap().read_dir().unwrap().count(), 2);
    }

    #[test]
    fn streamed_playlist_entries_survive_a_round_trip_and_append_without_downloads() {
        let fixture = crate::core::library::tests::TestLibrary::new();
        let store = fixture.0.join("streaming.json");
        let tracks = [
            Resolution::YouTube(serde_json::from_value(serde_json::json!({
                "id": "ExampleId01", "title": "First", "artist": "Artist", "webpage_url": "https://music.youtube.com/watch?v=ExampleId01"
            })).unwrap()),
            Resolution::Yandex(serde_json::from_value(serde_json::json!({
                "id": 10, "title": "Second", "artist": "Artist", "album": "Album", "available": true
            })).unwrap()),
            Resolution::SoundCloud(serde_json::from_value(serde_json::json!({
                "id": "20", "title": "Third", "artist": "Artist"
            })).unwrap()),
        ];
        for resolution in tracks {
            Store::add_track(
                &store,
                "Потоки",
                ImportedEntry {
                    original: OriginalTrack::default(),
                    resolution,
                },
            )
            .unwrap();
        }
        let current = Store::load(&store).unwrap();
        let list = &current.playlists[0];
        assert_eq!(
            list.counts(),
            Counts {
                local: 0,
                youtube: 1,
                remote: 2,
                missed: 0
            }
        );
        assert!(matches!(&list.entries[1].resolution, Resolution::Yandex(track) if track.id == 10));
        assert!(
            matches!(&list.entries[2].resolution, Resolution::SoundCloud(track) if track.id == "20")
        );
    }

    #[test]
    fn older_store_loads_and_unrecognized_versions_are_preserved() {
        let fixture = TestLibrary::new();
        let path = fixture.file(
            "older.json",
            br#"{"playlists":[{"name":"Old","entries":[]}]}"#,
        );
        assert_eq!(Store::load(&path).unwrap().playlists[0].name, "Old");
        let data = br#"{"version":99,"playlists":[]}"#;
        let future = fixture.file("future.json", data);
        assert!(Store::append(&future, playlist("Song", &path), &AtomicBool::new(false)).is_err());
        assert_eq!(std::fs::read(future).unwrap(), data);
    }
}
