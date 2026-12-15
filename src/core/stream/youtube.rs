use super::{download_tags, opus_remux};
use crate::core::library::{is_supported_audio, regular_file};
use crate::core::queue::ResolveKey;
use crate::core::stream::http_source::signed_expiry;
use crate::core::stream::radio::search_radio_stations;
use crate::core::stream::youtube_helper::{
    Helper, HelperError, bundled_ejs, find_managed_yt_dlp, find_yt_dlp, run_yt_dlp_with_auth,
};
use crate::core::types::{RadioStation, TrackSource, YtTrackItem};
use crate::core::ytm::model::YtmCapabilities;
use crate::core::ytm::{innertube, model::valid_video_id, secrets::PrivateDir, session::Session};
use crossbeam_channel::{Receiver, Sender, bounded};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
pub const YT_DLP_BIN_NAME: &str = "yt-dlp.exe";
#[cfg(not(windows))]
pub const YT_DLP_BIN_NAME: &str = "yt-dlp";

#[derive(Clone)]
pub enum StreamRequest {
    YtDownload {
        item: YtTrackItem,
        dest_dir: PathBuf,
        refresh_tags: bool,
        fallback_dir: Option<PathBuf>,
        session: Session,
        generation: u64,
        job: u64,
        cancel: Arc<AtomicBool>,
    },
    YtProbeHelper,
    YtInstallHelper,
    RadioSearch {
        query: String,
    },
}

#[derive(Debug, Clone)]
pub enum StreamResult {
    YtDownload {
        generation: u64,
        job: u64,
        result: Result<DownloadedFile, String>,
    },
    YtHelperProbed(YtmCapabilities),
    YtHelperInstalled(YtmCapabilities),
    YtHelperFailed(String),
    RadioSearchFailed(String),
    RadioSearchDone(Vec<RadioStation>),
}

#[derive(Debug, Clone)]
pub struct DownloadedFile {
    pub path: PathBuf,
    pub already_present: bool,
    pub cover_missing: bool,
}

fn helper_capabilities(managed_only: bool) -> Result<YtmCapabilities, HelperError> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let helper = if managed_only {
        find_managed_yt_dlp(deadline)
    } else {
        find_yt_dlp(deadline, &|| false)
    }?;
    let helper = helper.with_runtime(deadline, &|| false);
    let runtime = helper
        .runtime
        .as_ref()
        .map(|runtime| format!("{} {}", runtime.name, runtime.version));
    let ejs = bundled_ejs(&helper, deadline);
    Ok(YtmCapabilities {
        helper: true,
        helper_version: Some(helper.version),
        helper_path: Some(helper.path),
        probe_error: None,
        runtime,
        ejs,
        checking: false,
    })
}

pub fn spawn_stream_worker() -> (Sender<StreamRequest>, Receiver<StreamResult>) {
    let (req_tx, req_rx) = bounded::<StreamRequest>(32);
    let (res_tx, res_rx) = bounded::<StreamResult>(32);

    std::thread::Builder::new()
        .name("stream-worker".into())
        .spawn(move || {
            while let Ok(req) = req_rx.recv() {
                let res = match req {
                    StreamRequest::YtDownload {
                        item,
                        dest_dir,
                        refresh_tags,
                        fallback_dir,
                        session,
                        generation,
                        job,
                        cancel,
                    } => {
                        let tx = res_tx.clone();
                        let spawn = std::thread::Builder::new()
                            .name("youtube-download".into())
                            .spawn(move || {
                                let cancelled =
                                    || cancel.load(Ordering::Acquire) || !session.active();
                                let result = if refresh_tags {
                                    refresh_download_tags(
                                        &item,
                                        &dest_dir,
                                        fallback_dir.as_deref(),
                                        &cancelled,
                                    )
                                } else {
                                    yt_download(&item, &dest_dir, &session, &cancelled)
                                };
                                let _ = tx.send(StreamResult::YtDownload {
                                    generation,
                                    job,
                                    result,
                                });
                            });
                        if spawn.is_ok() {
                            continue;
                        }
                        StreamResult::YtDownload {
                            generation,
                            job,
                            result: Err("Не удалось запустить скачивание".into()),
                        }
                    }
                    StreamRequest::YtProbeHelper => StreamResult::YtHelperProbed(
                        helper_capabilities(false).unwrap_or_else(|error| YtmCapabilities {
                            probe_error: Some(error.message()),
                            ..YtmCapabilities::default()
                        }),
                    ),
                    StreamRequest::YtInstallHelper => install_yt_dlp_helper(),
                    StreamRequest::RadioSearch { query } => match search_radio_stations(&query) {
                        Ok(list) => StreamResult::RadioSearchDone(list),
                        Err(e) => StreamResult::RadioSearchFailed(e),
                    },
                };
                let _ = res_tx.send(res);
            }
        })
        .ok();

    (req_tx, res_rx)
}

#[derive(Debug, Clone)]
pub struct ResolvedSource {
    pub item: YtTrackItem,
    pub source: TrackSource,
    pub duration_ms: Option<u64>,
    pub fetched_at: Instant,
}

const CACHE_CAPACITY: usize = 256;
const DEFAULT_URL_TTL: Duration = Duration::from_secs(15 * 60);
const URL_MARGIN_SECS: u64 = 60;

#[derive(Default)]
pub struct ResolvedCache {
    entries: HashMap<String, (ResolvedSource, SystemTime)>,
}

impl ResolvedSource {
    fn signed_deadline(&self) -> Option<SystemTime> {
        let TrackSource::HttpVod { url, .. } = &self.source else {
            return None;
        };
        signed_expiry(url)?
            .checked_sub(Duration::from_secs(URL_MARGIN_SECS))
            .or(Some(UNIX_EPOCH))
    }

    pub fn url_is_fresh(&self) -> bool {
        self.signed_deadline()
            .is_none_or(|deadline| deadline > SystemTime::now())
    }
}

impl ResolvedCache {
    pub fn get(&mut self, id: &str, now: SystemTime) -> Option<ResolvedSource> {
        let (resolved, expires_at) = self.entries.get(id)?;
        if *expires_at > now {
            return Some(resolved.clone());
        }
        self.entries.remove(id);
        None
    }

    pub fn invalidate(&mut self, id: &str, rejected: &TrackSource) {
        let TrackSource::HttpVod { url: rejected, .. } = rejected else {
            return;
        };
        if self.entries.get(id).is_some_and(|(resolved, _)| {
            matches!(&resolved.source, TrackSource::HttpVod { url, .. } if url == rejected)
        }) {
            self.entries.remove(id);
        }
    }

    pub fn insert(&mut self, resolved: &ResolvedSource, now: SystemTime) {
        let deadline = resolved.signed_deadline().unwrap_or(now + DEFAULT_URL_TTL);
        if deadline <= now {
            return;
        }
        if self.entries.len() >= CACHE_CAPACITY
            && !self.entries.contains_key(&resolved.item.id)
            && let Some(id) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, expiry))| expiry)
                .map(|(id, _)| id.clone())
        {
            self.entries.remove(&id);
        }
        self.entries
            .insert(resolved.item.id.clone(), (resolved.clone(), deadline));
    }
}

#[derive(Default)]
pub struct CancelOnDrop(Arc<AtomicBool>);

impl CancelOnDrop {
    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0)
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub struct ResolveRequest {
    pub key: ResolveKey,
    pub item: YtTrackItem,
    pub force_refresh: bool,
    pub cancel: Arc<AtomicBool>,
    pub session: Session,
}

pub struct ResolveResponse {
    pub key: ResolveKey,
    pub result: Result<ResolvedSource, String>,
}

pub fn spawn_resolver(name: &str, responses: Sender<ResolveResponse>) -> Sender<ResolveRequest> {
    let (tx, rx) = bounded::<ResolveRequest>(8);
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let agent = innertube::player_agent();
            while let Ok(mut request) = rx.recv() {
                // Newer work supersedes pending work in this lane.
                while let Ok(newer) = rx.try_recv() {
                    request = newer;
                }
                let cancelled =
                    || request.cancel.load(Ordering::Acquire) || !request.session.active();
                if cancelled() {
                    continue;
                }
                let result = yt_resolve(
                    &request.item,
                    request.force_refresh,
                    &request.session,
                    cancelled,
                    || innertube::fetch_player(&agent, &request.item.id),
                );
                if cancelled() {
                    continue;
                }
                if responses
                    .send(ResolveResponse {
                        key: request.key,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .expect("Не удалось запустить resolver YouTube");
    tx
}

fn resolve_args<'a>(session: &Session, url: &'a str) -> Vec<&'a str> {
    let mut args = vec!["--skip-download"];
    if matches!(session, Session::Guest) {
        args.extend([
            "--extractor-args",
            "youtube:player_client=android_vr,ios,web,default",
        ]);
    }
    args.extend([
        "-f",
        "bestaudio[ext=webm]/bestaudio[ext=m4a]/bestaudio",
        "--print",
        "%(.{url,ext,protocol,http_headers,duration,thumbnail,artist,uploader,title})j",
        url,
    ]);
    args
}

fn yt_resolve(
    item: &YtTrackItem,
    force_refresh: bool,
    session: &Session,
    cancelled: impl Fn() -> bool,
    fetch_player: impl Fn() -> Option<Value>,
) -> Result<ResolvedSource, String> {
    if !valid_video_id(&item.id) {
        return Err("Некорректный идентификатор видео YouTube".into());
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    let try_direct = || {
        if !matches!(session, Session::Guest) || cancelled() {
            return None;
        }
        let root = fetch_player()?;
        if cancelled() {
            return None;
        }
        let audio = innertube::direct_audio(&root)?;
        let mut item = item.clone();
        let details = &root["videoDetails"];
        if item.title.starts_with("YouTube · ")
            && let Some(title) = details["title"].as_str()
        {
            item.title = title.into();
        }
        if matches!(item.artist.as_str(), "YouTube" | "YouTube Music")
            && let Some(author) = details["author"].as_str()
        {
            item.artist = author.replace(" - Topic", "");
        }
        item.thumbnail = item.thumbnail.or_else(|| {
            details
                .pointer("/thumbnail/thumbnails")?
                .as_array()?
                .last()?["url"]
                .as_str()
                .map(str::to_owned)
        });
        item.duration_ms = Some(audio.duration_ms);
        let resolved = ResolvedSource {
            source: TrackSource::HttpVod {
                url: audio.url.into(),
                ext: audio.ext.into(),
                headers: vec![("User-Agent".into(), innertube::PLAYER_USER_AGENT.into())],
                cover_url: item.thumbnail.clone(),
            },
            duration_ms: item.duration_ms,
            fetched_at: Instant::now(),
            item,
        };
        Some(resolved)
    };
    if !force_refresh && let Some(resolved) = try_direct() {
        return Ok(resolved);
    }
    let helper = match find_yt_dlp(deadline, &cancelled) {
        Ok(helper) => helper.with_runtime(deadline, &cancelled),
        Err(HelperError::Missing | HelperError::Incompatible) if force_refresh => {
            return try_direct()
                .ok_or_else(|| "Не удалось обновить ссылку на аудио YouTube".into());
        }
        Err(error) => return Err(error.message().into()),
    };

    let url = format!("https://music.youtube.com/watch?v={}", item.id);
    let args = resolve_args(session, &url);
    let out = run_yt_dlp_with_auth(&helper, &args, session, deadline, &cancelled)?;

    let Ok(v) = serde_json::from_slice::<Value>(&out.stdout) else {
        return Err("Некорректный JSON от yt-dlp".into());
    };

    let Some(stream_url) = v.get("url").and_then(|s| s.as_str()) else {
        return Err("YouTube не вернул прямую аудиоссылку".into());
    };

    if !url::Url::parse(stream_url)
        .is_ok_and(|url| url.scheme() == "https" && url.host_str().is_some())
        || v["protocol"]
            .as_str()
            .is_some_and(|protocol| protocol != "https")
    {
        return Err(HelperError::Format.message().into());
    }
    let ext = v
        .get("ext")
        .and_then(|s| s.as_str())
        .unwrap_or("m4a")
        .to_ascii_lowercase();

    let mut headers = Vec::new();
    if let Some(obj) = v.get("http_headers").and_then(|h| h.as_object()) {
        for (k, val) in obj {
            if let Some(vs) = val.as_str() {
                headers.push((k.clone(), vs.to_string()));
            }
        }
    }

    let duration_ms = v
        .get("duration")
        .and_then(|d| d.as_f64())
        .map(|s| (s * 1000.0) as u64)
        .or(item.duration_ms);

    let cover_url = item.thumbnail.clone().or_else(|| {
        v.get("thumbnail")
            .and_then(|s| s.as_str())
            .map(|s| s.to_string())
    });

    let mut updated = item.clone();
    if updated.artist == "YouTube" || updated.artist == "YouTube Music" {
        if let Some(a) = v
            .get("artist")
            .and_then(Value::as_str)
            .or_else(|| v["uploader"].as_str())
        {
            updated.artist = a.replace(" - Topic", "");
        }
    }
    if updated.title.starts_with("YouTube · ")
        && let Some(title) = v["title"].as_str()
    {
        updated.title = title.into();
    }
    updated.duration_ms = duration_ms;
    updated.thumbnail = cover_url.clone();

    wait_for_stream_ready_with_delays(
        stream_url,
        &headers,
        session,
        &[
            Duration::from_millis(1500),
            Duration::from_millis(1500),
            Duration::from_millis(1000),
            Duration::from_millis(1500),
            Duration::from_millis(1500),
        ],
    )?;

    Ok(ResolvedSource {
        item: updated,
        source: TrackSource::HttpVod {
            url: stream_url.to_string(),
            ext,
            headers,
            cover_url,
        },
        duration_ms,
        fetched_at: Instant::now(),
    })
}

fn probe_stream_status(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
) -> Option<u16> {
    let mut req = agent
        .get(url)
        .header("Accept-Encoding", "identity")
        .header("Range", "bytes=0-0");
    for (key, value) in headers {
        if !key.eq_ignore_ascii_case("accept-encoding") && !key.eq_ignore_ascii_case("range") {
            req = req.header(key.as_str(), value.as_str());
        }
    }
    req.config()
        .http_status_as_error(false)
        .build()
        .call()
        .ok()
        .map(|resp| resp.status().as_u16())
}

fn sleep_while_active(duration: Duration, session: &Session) -> Result<(), String> {
    let deadline = std::time::Instant::now() + duration;
    while std::time::Instant::now() < deadline {
        if !session.active() {
            return Err("Сессия YouTube завершена".into());
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    if !session.active() {
        return Err("Сессия YouTube завершена".into());
    }
    Ok(())
}

/// YouTube TVHTML5 stream URLs initially return 403 until a short activation delay elapses.
fn wait_for_stream_ready_with_delays(
    url: &str,
    headers: &[(String, String)],
    session: &Session,
    delays: &[Duration],
) -> Result<(), String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .build()
        .new_agent();
    for delay in std::iter::once(&Duration::ZERO).chain(delays.iter()) {
        if !delay.is_zero() {
            sleep_while_active(*delay, session)?;
        }
        if probe_stream_status(&agent, url, headers) != Some(403) {
            return Ok(());
        }
    }
    Ok(())
}

fn yt_download(
    item: &YtTrackItem,
    dest_dir: &Path,
    session: &Session,
    cancelled: &impl Fn() -> bool,
) -> Result<DownloadedFile, String> {
    DownloadQueue::new(dest_dir.to_owned()).download(item, session, cancelled)
}

pub(crate) struct DownloadQueue {
    dest_dir: PathBuf,
    prepared: Option<Result<PathBuf, HelperError>>,
    helper: Option<Result<Helper, HelperError>>,
}

impl DownloadQueue {
    pub fn new(dest_dir: PathBuf) -> Self {
        Self {
            dest_dir,
            prepared: None,
            helper: None,
        }
    }

    pub fn download(
        &mut self,
        item: &YtTrackItem,
        session: &Session,
        cancelled: &impl Fn() -> bool,
    ) -> Result<DownloadedFile, String> {
        if !valid_video_id(&item.id) {
            return Err("Некорректный ID YouTube".into());
        }
        if cancelled() {
            return Err(HelperError::Cancelled.message().into());
        }
        let dest_dir = self
            .prepared
            .get_or_insert_with(|| {
                prepare_destination(&self.dest_dir).map_err(|_| HelperError::Destination)
            })
            .as_ref()
            .map_err(|error| error.message())?;
        if let Some(file) = existing_download(dest_dir, &item.id) {
            return Ok(file);
        }
        let helper = self
            .helper
            .get_or_insert_with(|| {
                let deadline = Instant::now() + Duration::from_secs(8);
                find_yt_dlp(deadline, cancelled)
                    .map(|helper| helper.with_runtime(deadline, cancelled))
            })
            .as_ref()
            .map_err(|error| error.message())?;
        download_with_helper(
            helper,
            item,
            dest_dir,
            session,
            Instant::now() + Duration::from_secs(300),
            cancelled,
        )
    }
}

fn refresh_download_tags(
    item: &YtTrackItem,
    dest_dir: &Path,
    fallback: Option<&Path>,
    cancelled: &impl Fn() -> bool,
) -> Result<DownloadedFile, String> {
    if !valid_video_id(&item.id) {
        return Err("Некорректный ID YouTube".into());
    }
    let file = existing_download(dest_dir, &item.id)
        .or_else(|| fallback.and_then(|folder| existing_download(folder, &item.id)))
        .ok_or("Скачанный файл этого трека не найден в папке загрузки")?;
    let dest_dir = file.path.parent().unwrap_or(dest_dir);

    let metadata_error = || "Не удалось обновить теги скачанного файла";
    let _lock = crate::config::lock_atomic_write(&dest_dir.join(".music-cli-downloads"))
        .map_err(|_| metadata_error())?;
    let staging = PrivateDir::in_directory(dest_dir).map_err(|_| metadata_error())?;
    let temp = staging
        .directory()
        .join(file.path.file_name().ok_or_else(metadata_error)?);
    std::fs::copy(&file.path, &temp).map_err(|_| metadata_error())?;
    let cover_missing = !download_tags::refresh(&temp, item, cancelled)?;
    if cancelled() {
        return Err(HelperError::Cancelled.message().into());
    }
    std::fs::rename(&temp, &file.path).map_err(|_| metadata_error())?;
    Ok(DownloadedFile {
        path: file.path,
        already_present: false,
        cover_missing,
    })
}

fn prepare_destination(dest_dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    let dir = PrivateDir::in_directory(dest_dir)?;
    crate::core::ytm::secrets::write_private(&dir.path(), b"")?;
    dir.close()?;
    dest_dir.canonicalize()
}

fn existing_download(dest_dir: &Path, id: &str) -> Option<DownloadedFile> {
    let suffix = format!(" [{id}]");
    let path = dest_dir
        .read_dir()
        .ok()?
        .filter_map(Result::ok)
        .find_map(|entry| {
            let path = entry.path();
            (path
                .file_stem()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(&suffix))
                && is_supported_audio(&path)
                && regular_file(&path))
            .then_some(path)
        })?;
    Some(DownloadedFile {
        path,
        already_present: true,
        cover_missing: false,
    })
}

fn download_with_helper(
    helper: &Helper,
    item: &YtTrackItem,
    dest_dir: &Path,
    session: &Session,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<DownloadedFile, String> {
    let destination_error = || HelperError::Destination.message();
    let staging = PrivateDir::in_directory(dest_dir).map_err(|_| destination_error())?;
    let path = staging.directory().to_str().ok_or_else(destination_error)?;
    let output_path = format!("home:{path}");
    let url = format!("https://music.youtube.com/watch?v={}", item.id);
    let args = [
        "--no-overwrites",
        "--no-simulate",
        "--print",
        download_tags::PRINT,
        "-f",
        "bestaudio[ext=m4a]/bestaudio[ext=webm][acodec=opus]/bestaudio[ext=opus]/bestaudio[ext=ogg]/bestaudio[ext=mp3]/bestaudio[ext=flac]",
        "-P",
        &output_path,
        "-o",
        "%(uploader).60B - %(title).110B [%(id)s].%(ext)s",
        &url,
    ];

    let output = run_yt_dlp_with_auth(helper, &args, session, deadline, cancelled)?;
    let info: download_tags::DownloadInfo = serde_json::from_slice(&output.stdout)
        .map_err(|_| "yt-dlp не вернул метаданные скачанного файла")?;
    if !regular_file(&info.filepath) {
        return Err(destination_error().into());
    }
    let mut temporary = info
        .filepath
        .canonicalize()
        .map_err(|_| destination_error())?;
    let staging_path = staging
        .directory()
        .canonicalize()
        .map_err(|_| destination_error())?;
    if temporary.parent() != Some(staging_path.as_path()) {
        return Err(destination_error().into());
    }
    if temporary
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("webm"))
    {
        let opus = temporary.with_extension("opus");
        opus_remux::webm_to_ogg(&temporary, &opus, cancelled).map_err(|error| {
            if error.kind() == std::io::ErrorKind::Interrupted {
                HelperError::Cancelled.message()
            } else {
                "Не удалось преобразовать контейнер WebM Opus"
            }
        })?;
        temporary = opus;
    }
    let cover_missing = !info.write_to(&temporary, item, cancelled)?;
    let path = dest_dir.join(temporary.file_name().ok_or_else(destination_error)?);
    let _lock = crate::config::lock_atomic_write(&dest_dir.join(".music-cli-downloads"))
        .map_err(|_| destination_error())?;
    if cancelled() {
        return Err(HelperError::Cancelled.message().into());
    }
    if let Some(file) = existing_download(dest_dir, &item.id) {
        return Ok(file);
    }
    if path.symlink_metadata().is_ok() {
        return Err(destination_error().into());
    }
    std::fs::rename(temporary, &path).map_err(|_| destination_error())?;
    Ok(DownloadedFile {
        path,
        already_present: false,
        cover_missing,
    })
}

fn install_yt_dlp_helper() -> StreamResult {
    if cfg!(target_os = "android") {
        return StreamResult::YtHelperFailed(
            "Установи или обнови yt-dlp в Termux: python -m pip install -U 'yt-dlp[default]'"
                .into(),
        );
    }
    if let Err(error) = super::youtube_install::install() {
        return StreamResult::YtHelperFailed(error.message().into());
    }
    match helper_capabilities(true) {
        Ok(capabilities) => StreamResult::YtHelperInstalled(capabilities),
        Err(error) => StreamResult::YtHelperFailed(error.message().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ytm::model::{YtmItem, track};

    #[test]
    fn cookie_playback_lets_the_helper_choose_compatible_clients() {
        let url = "https://music.youtube.com/watch?v=SampleID001";
        let guest = resolve_args(&Session::Guest, url);
        assert!(guest.contains(&"--extractor-args"));
        let account = resolve_args(&Session::fixture_cookies("listener"), url);
        assert!(!account.contains(&"--extractor-args"));
        assert_eq!(account.last(), Some(&url));
    }

    #[test]
    fn prepares_a_missing_download_folder_without_replacing_an_existing_file() {
        let fixture = crate::core::library::tests::TestLibrary::new();
        let target = fixture.0.join("new").join("downloads");
        let prepared = prepare_destination(&target).unwrap();
        assert_eq!(prepared, target.canonicalize().unwrap());
        assert_eq!(prepared.read_dir().unwrap().count(), 0);
        let file = fixture.file("existing.txt", b"keep");
        assert!(prepare_destination(&file).is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"keep");
    }

    fn source(url: &str) -> ResolvedSource {
        let YtmItem::Track { item, .. } = track(
            "SampleID001",
            "Title".into(),
            "Artist".into(),
            None,
            None,
            None,
        ) else {
            unreachable!()
        };
        ResolvedSource {
            item,
            source: TrackSource::HttpVod {
                url: url.into(),
                ext: "webm".into(),
                headers: Vec::new(),
                cover_url: None,
            },
            duration_ms: None,
            fetched_at: Instant::now(),
        }
    }

    #[test]
    fn cache_honors_signed_expiry_margin_and_default_ttl() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000);
        let mut cache = ResolvedCache::default();
        let signed = source("https://example.com/audio?expire=1300");
        cache.insert(&signed, now);
        assert!(
            cache
                .get(&signed.item.id, now + Duration::from_secs(239))
                .is_some()
        );
        assert!(
            cache
                .get(&signed.item.id, now + Duration::from_secs(240))
                .is_none()
        );
        let unsigned = source("https://example.com/audio");
        cache.insert(&unsigned, now);
        assert!(
            cache
                .get(
                    &unsigned.item.id,
                    now + DEFAULT_URL_TTL - Duration::from_secs(1)
                )
                .is_some()
        );
        assert!(
            cache
                .get(&unsigned.item.id, now + DEFAULT_URL_TTL)
                .is_none()
        );
    }

    #[test]
    fn rejecting_an_old_source_keeps_a_newly_opened_one() {
        let mut cache = ResolvedCache::default();
        let now = SystemTime::now();
        let old = source("https://example.com/first");
        let fresh = source("https://example.com/fresh");
        let id = &old.item.id;
        cache.insert(&old, now);
        cache.invalidate(id, &old.source);
        assert!(cache.get(id, now).is_none());
        cache.insert(&fresh, now);
        cache.invalidate(id, &old.source);
        assert_eq!(cache.get(id, now).unwrap().source, fresh.source);
    }

    #[test]
    fn wait_for_stream_ready_retries_initial_403_until_ready() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            for index in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                assert!(req.contains("range: bytes=0-0"));
                let status = if index < 2 {
                    "403 Forbidden"
                } else {
                    "206 Partial Content"
                };
                let resp =
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });
        let session = Session::default();
        wait_for_stream_ready_with_delays(
            &format!("http://{addr}/audio"),
            &[],
            &session,
            &[Duration::from_millis(10), Duration::from_millis(10)],
        )
        .unwrap();
        worker.join().unwrap();
    }
}
