use super::youtube::YT_DLP_BIN_NAME;
use crate::core::ytm::session::{COOKIE_EXPIRED, Session};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

// The standalone yt-dlp binary may need several seconds to unpack on startup.
const YT_DLP_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const RUNTIME_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperError {
    Missing,
    Incompatible,
    Launch,
    Timeout,
    Cancelled,
    Login,
    CookiesExpired,
    NoRuntime,
    MissingEjs,
    Challenge,
    Format,
    Unavailable,
    Network,
    RateLimited,
    Destination,
    Failed,
}

impl HelperError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Missing => "yt-dlp не найден. Нажми I во вкладке YouTube, чтобы установить",
            Self::Incompatible => "Версия yt-dlp устарела. Обнови помощник в настройках",
            Self::Launch => "Не удалось запустить yt-dlp. Проверь установку",
            Self::Timeout => "yt-dlp не ответил вовремя. Повтори попытку",
            Self::Cancelled => "Операция YouTube отменена",
            Self::Login => "YouTube запросил вход. Импортируй cookies YouTube Music в настройках",
            Self::CookiesExpired => COOKIE_EXPIRED,
            Self::NoRuntime => "Установи совместимый Deno или Node и повтори запуск",
            Self::MissingEjs => {
                "Проверь yt-dlp-ejs. Обнови официальный yt-dlp или пакет yt-dlp[default]"
            }
            Self::Challenge => {
                "yt-dlp не решил JavaScript-задачу YouTube. Обнови yt-dlp и JS runtime"
            }
            Self::Unavailable => "Видео YouTube недоступно, скрыто или удалено",
            Self::Format => "YouTube не предоставил доступный аудиоформат",
            Self::Network => "Сетевой сбой YouTube. Проверь соединение и прокси в O",
            Self::RateLimited => "YouTube ограничил частоту запросов. Попробуй позже",
            Self::Destination => "Не удалось записать файл. Выбери доступную папку",
            Self::Failed => "yt-dlp не получил доступ к аудио. Повтори попытку",
        }
    }
}

pub struct Helper {
    pub path: PathBuf,
    pub version: String,
    pub runtime: Option<JsRuntime>,
}

impl Helper {
    pub fn with_runtime(mut self, deadline: Instant, cancelled: &impl Fn() -> bool) -> Self {
        self.runtime = find_js_runtime(&self, deadline, cancelled);
        self
    }
}

pub struct JsRuntime {
    pub name: &'static str,
    pub version: String,
    path: PathBuf,
}

fn path_candidates(name: &str) -> std::vec::IntoIter<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .collect::<Vec<_>>()
        .into_iter()
}

pub fn find_yt_dlp(
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<Helper, HelperError> {
    let current = std::env::current_exe()
        .ok()
        .and_then(|path| Some(path.parent()?.join(YT_DLP_BIN_NAME)));
    let managed = super::youtube_install::managed_path();
    let candidates = [managed]
        .into_iter()
        .chain(current)
        .chain(path_candidates(YT_DLP_BIN_NAME));
    select_helper(candidates, deadline, cancelled)
}

pub(super) fn find_managed_yt_dlp(deadline: Instant) -> Result<Helper, HelperError> {
    let path = super::youtube_install::managed_path();
    select_helper(std::iter::once(path), deadline, &|| false)
}

fn select_helper(
    candidates: impl Iterator<Item = PathBuf>,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<Helper, HelperError> {
    let mut error = HelperError::Missing;
    let mut seen = std::collections::HashSet::new();
    for path in candidates.filter(|path| path.is_file()) {
        if !seen.insert(path.clone()) {
            continue;
        }
        check(deadline, cancelled)?;
        let mut command = hidden_cmd(&path);
        command.args(["--ignore-config", "--no-plugin-dirs", "--version"]);
        match run(
            &mut command,
            deadline.min(Instant::now() + YT_DLP_PROBE_TIMEOUT),
            cancelled,
        ) {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                if let Some((version, display)) = parse_version(text.trim())
                    && version >= [2025, 11, 12]
                {
                    return Ok(Helper {
                        path,
                        version: display,
                        runtime: None,
                    });
                }
            }
            Err(HelperError::Cancelled) => return Err(HelperError::Cancelled),
            Err(cause) => {
                error = cause;
                continue;
            }
            Ok(_) => {
                error = HelperError::Launch;
                continue;
            }
        }
        error = HelperError::Incompatible;
    }
    check(deadline, cancelled)?;
    Err(error)
}

fn find_js_runtime(
    helper: &Helper,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Option<JsRuntime> {
    let candidates = ["deno", "node", "quickjs", "bun"]
        .into_iter()
        .flat_map(|name| {
            let exe = if name == "quickjs" { "qjs" } else { name };
            let exe = format!("{exe}{}", std::env::consts::EXE_SUFFIX);
            let adjacent = helper.path.parent().map(|dir| dir.join(&exe));
            adjacent
                .into_iter()
                .chain(path_candidates(&exe))
                .map(move |path| (name, path))
        });
    select_runtime(candidates, deadline, cancelled)
}

fn select_runtime(
    candidates: impl Iterator<Item = (&'static str, PathBuf)>,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Option<JsRuntime> {
    let mut seen = std::collections::HashSet::new();
    for (name, path) in candidates.filter(|(_, path)| path.is_file()) {
        if !seen.insert(path.clone()) {
            continue;
        }
        check(deadline, cancelled).ok()?;
        let mut command = hidden_cmd(&path);
        command.arg(if name == "quickjs" { "-h" } else { "--version" });
        let result = run(
            &mut command,
            deadline.min(Instant::now() + RUNTIME_PROBE_TIMEOUT),
            cancelled,
        );
        if let Ok(output) = result
            && let Some(version) = runtime_version(name, &output)
        {
            return Some(JsRuntime {
                name,
                version,
                path,
            });
        }
    }
    None
}

fn parse_version(text: &str) -> Option<([u32; 3], String)> {
    let version = text.strip_prefix('v').unwrap_or(text);
    let version = version
        .split(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | '-'))
        .next()?;
    let mut numbers = version.split(['.', '-']);
    let parts = [
        numbers.next()?.parse().ok()?,
        numbers.next()?.parse().ok()?,
        numbers.next()?.parse().ok()?,
    ];
    Some((parts, format!("{}.{}.{}", parts[0], parts[1], parts[2])))
}

fn runtime_version(name: &str, output: &Output) -> Option<String> {
    if name != "quickjs" && !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stdout.lines().chain(stderr.lines()).find_map(|line| {
        let line = line.trim();
        let text = match name {
            "deno" => line.strip_prefix("deno ")?,
            "quickjs" => line
                .strip_prefix("QuickJS-ng version ")
                .or_else(|| line.strip_prefix("QuickJS version "))?,
            _ => line,
        };
        let (version, display) = parse_version(text)?;
        let supported = match name {
            "deno" => version >= [2, 3, 0],
            "node" => version >= [22, 0, 0],
            "quickjs" => line.starts_with("QuickJS-ng") || version >= [2023, 12, 9],
            "bun" => ([1, 2, 11]..=[1, 3, 14]).contains(&version),
            _ => false,
        };
        supported.then_some(display)
    })
}

pub fn bundled_ejs(helper: &Helper, deadline: Instant) -> Option<bool> {
    let mut command = hidden_cmd(&helper.path);
    // file: URLs are disabled by yt-dlp. This initializes its diagnostics without hitting YouTube.
    command.args([
        "--ignore-config",
        "--no-cache-dir",
        "--no-plugin-dirs",
        "--no-js-runtimes",
        "--verbose",
        "--simulate",
        "file:///music-cli-helper-probe",
    ]);
    let output = run(
        &mut command,
        deadline.min(Instant::now() + YT_DLP_PROBE_TIMEOUT),
        &|| false,
    )
    .ok()?;
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .find(|line| line.starts_with("[debug] Optional libraries:"))
        .map(|line| line.contains("yt_dlp_ejs"))
}

pub(crate) fn hidden_cmd(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

#[cfg(windows)]
fn subprocess_job(child: &std::process::Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::*;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // The owned handle closes the job and terminates any remaining children.
    unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return None;
        }
        let job = OwnedHandle::from_raw_handle(handle);
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0
        {
            return None;
        }
        Some(job)
    }
}

fn check(deadline: Instant, cancelled: &impl Fn() -> bool) -> Result<(), HelperError> {
    if cancelled() {
        Err(HelperError::Cancelled)
    } else if Instant::now() >= deadline {
        Err(HelperError::Timeout)
    } else {
        Ok(())
    }
}

fn run(
    command: &mut Command,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<Output, HelperError> {
    fn drain(mut reader: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut captured = Vec::new();
            let _ = (&mut reader).take(MAX_OUTPUT).read_to_end(&mut captured);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
            captured
        })
    }

    check(deadline, cancelled)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| HelperError::Launch)?;
    #[cfg(windows)]
    let _job = subprocess_job(&child);
    let stdout = drain(child.stdout.take().expect("piped stdout"));
    let stderr = drain(child.stderr.take().expect("piped stderr"));
    let result = (|| {
        let status = loop {
            check(deadline, cancelled)?;
            if let Some(status) = child.try_wait().map_err(|_| HelperError::Launch)? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        while !stdout.is_finished() || !stderr.is_finished() {
            check(deadline, cancelled)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(status)
    })();
    match result {
        Ok(status) => Ok(Output {
            status,
            stdout: stdout.join().map_err(|_| HelperError::Failed)?,
            stderr: stderr.join().map_err(|_| HelperError::Failed)?,
        }),
        Err(error) => {
            #[cfg(unix)]
            if let Some(group) = rustix::process::Pid::from_raw(child.id() as i32) {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
            #[cfg(windows)]
            drop(_job);
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

pub fn run_yt_dlp_with_auth(
    helper: &Helper,
    args: &[&str],
    session: &Session,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<Output, String> {
    if args.iter().any(|arg| {
        arg.get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"))
    }) {
        return Err("Локальные URL отключены для yt-dlp".into());
    }
    let cancelled = || cancelled() || !session.active();
    let jar = session.extractor_cookies()?;
    let mut command = hidden_cmd(&helper.path);
    command.args([
        "--ignore-config",
        "--no-cache-dir",
        "--no-plugin-dirs",
        "--no-playlist",
        "--socket-timeout",
        "8",
        "--no-js-runtimes",
    ]);
    if let Some(runtime) = &helper.runtime {
        let mut spec = std::ffi::OsString::from(format!("{}:", runtime.name));
        spec.push(&runtime.path);
        command.arg("--js-runtimes").arg(spec);
    }
    let cookies = jar.as_ref().map(|jar| jar.export()).transpose()?;
    if let Some(cookies) = &cookies {
        command.arg("--cookies").arg(cookies.path());
    }
    if let Some(url) = args
        .last()
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
    {
        command
            .arg("--proxy")
            .arg(crate::core::proxy::helper_proxy(url)?);
    }
    command.args(args);
    let result = run(&mut command, deadline, &cancelled);
    if let Some(cookies) = cookies {
        cookies
            .close()
            .map_err(|_| "Не удалось очистить временные cookies")?;
    }
    let output = result.map_err(HelperError::message)?;
    if output.status.success() {
        return Ok(output);
    }
    let error = classify(
        &String::from_utf8_lossy(&output.stderr),
        helper.runtime.is_some(),
    );
    if error == HelperError::CookiesExpired && jar.is_some() {
        session.expire_cookies();
    }
    Err(error.message().into())
}

fn classify(stderr: &str, runtime: bool) -> HelperError {
    let stderr = stderr.to_ascii_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| stderr.contains(part));
    if has(&[
        "cookies are no longer valid",
        "cookies have expired",
        "cookies have likely been rotated",
        "cookies provided are no longer valid",
    ]) {
        HelperError::CookiesExpired
    } else if has(&["http error 429", "too many requests"]) {
        HelperError::RateLimited
    } else if has(&[
        "permission denied",
        "unable to open for writing",
        "no space left",
        "read-only file system",
        "unable to rename",
        "unable to create directory",
    ]) {
        HelperError::Destination
    } else if has(&["sign in", "login required", "use --cookies", "members-only"]) {
        HelperError::Login
    } else if has(&["no supported javascript runtime", "no supported js runtime"])
        || (!runtime && has(&["challenge solving", "javascript challenge"]))
    {
        HelperError::NoRuntime
    } else if has(&[
        "were skipped",
        "was skipped",
        "no challenge solver scripts",
        "yt-dlp-ejs is not installed",
    ]) && has(&["solver", "yt-dlp-ejs"])
    {
        HelperError::MissingEjs
    } else if has(&[
        "challenge solving failed",
        "challenge solver failed",
        "javascript challenge",
        "js challenge failed",
    ]) {
        HelperError::Challenge
    } else if has(&[
        "timed out",
        "connection reset",
        "connection refused",
        "getaddrinfo",
        "unable to download webpage",
        "unable to download api page",
        "network is unreachable",
        "proxyerror",
        "proxy connection",
        "tunnel connection failed",
        "http error 407",
        "http error 5",
    ]) {
        HelperError::Network
    } else if has(&[
        "video unavailable",
        "private video",
        "has been removed",
        "not available in your country",
    ]) {
        HelperError::Unavailable
    } else if has(&[
        "requested format is not available",
        "no video formats found",
        "no audio formats",
    ]) {
        HelperError::Format
    } else {
        HelperError::Failed
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::ytm::secrets::PrivateDir;

    pub fn fake_program(dir: &Path, name: &str, windows: &str, unix: &str) -> PathBuf {
        let path = dir.join(format!(
            "{name}.{}",
            if cfg!(windows) { "cmd" } else { "sh" }
        ));
        #[cfg(windows)]
        {
            let _ = unix;
            std::fs::write(
                &path,
                format!("@echo off\r\n{}", windows.replace('\n', "\r\n")),
            )
            .unwrap();
        }
        #[cfg(unix)]
        {
            let _ = windows;
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&path, format!("#!/bin/sh\n{unix}")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        path
    }

    #[test]
    fn verifies_helper_version_and_selects_node_after_incompatible_deno() {
        let dir = PrivateDir::temporary().unwrap();
        let marker = dir.path();
        let dir_path = marker.parent().unwrap();
        let old_helper = fake_program(dir_path, "old", "echo 2024.09.13\n", "echo 2024.09.13\n");
        let broken = fake_program(dir_path, "broken", "exit /b 3\n", "exit 3\n");
        let usable = fake_program(dir_path, "good", "echo 2026.11.23\n", "echo 2026.11.23\n");
        let deno = fake_program(
            dir_path,
            "old-deno",
            "echo deno 1.45.0\n",
            "echo deno 1.45.0\n",
        );
        let node = fake_program(dir_path, "node", "echo v22.2.0\n", "echo v22.2.0\n");
        let deadline = Instant::now() + Duration::from_secs(8);
        let helper = select_helper(
            [old_helper, broken, usable.clone()].into_iter(),
            deadline,
            &|| false,
        )
        .unwrap();
        assert_eq!(helper.path, usable);
        assert!(matches!(
            select_helper(std::iter::empty(), deadline, &|| false),
            Err(HelperError::Missing)
        ));
        for candidates in [
            vec![("node", node.clone())],
            vec![("deno", deno.clone()), ("node", node.clone())],
        ] {
            let runtime = select_runtime(candidates.into_iter(), deadline, &|| false).unwrap();
            assert_eq!(runtime.name, "node");
            assert_eq!(runtime.version, "22.2.0");
        }
    }

    #[test]
    fn detects_slow_starting_helper_and_reports_launch_failures() {
        let dir = PrivateDir::temporary().unwrap();
        let marker = dir.path();
        let dir_path = marker.parent().unwrap();
        let slow = fake_program(
            dir_path,
            "slow",
            "ping -n 4 127.0.0.1 >nul\necho 2026.12.06\n",
            "sleep 3\necho 2026.12.06\n",
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        let helper = select_helper(std::iter::once(slow), deadline, &|| false).unwrap();
        assert_eq!(helper.version, "2026.12.6");

        let invalid = dir_path.join("invalid.exe");
        std::fs::write(&invalid, b"invalid executable").unwrap();
        assert!(matches!(
            select_helper(std::iter::once(invalid), deadline, &|| false),
            Err(HelperError::Launch)
        ));
    }

    #[test]
    fn classifies_helper_failures_without_echoing_diagnostics() {
        let dir = PrivateDir::temporary().unwrap();
        let marker = dir.path();
        let dir_path = marker.parent().unwrap();
        for (index, (diagnostic, expected)) in [
            ("Sign in to confirm your age", HelperError::Login),
            (
                "No supported JavaScript runtime could be found",
                HelperError::NoRuntime,
            ),
            (
                "Remote component challenge solver script was skipped",
                HelperError::MissingEjs,
            ),
            ("n challenge solving failed", HelperError::Challenge),
            ("Requested format is not available", HelperError::Format),
            ("Connection reset", HelperError::Network),
            ("ProxyError: tunnel connection failed", HelperError::Network),
            ("Video unavailable", HelperError::Unavailable),
            (
                "The account cookies have likely been rotated",
                HelperError::CookiesExpired,
            ),
            ("HTTP Error 429", HelperError::RateLimited),
            ("cookies are no longer valid", HelperError::CookiesExpired),
        ]
        .into_iter()
        .enumerate()
        {
            let path = fake_program(
                dir_path,
                &format!("failure-{index}"),
                &format!("echo {diagnostic} fixture-private-value 1>&2\nexit /b 3\n"),
                &format!("echo '{diagnostic} fixture-private-value' >&2\nexit 3\n"),
            );
            let helper = Helper {
                path,
                version: String::new(),
                runtime: (expected == HelperError::Challenge).then(|| JsRuntime {
                    name: "node",
                    version: "22.0.0".into(),
                    path: dir_path.join("node"),
                }),
            };
            let session = Session::fixture_cookies("Fixture");
            let result = run_yt_dlp_with_auth(
                &helper,
                &[],
                &session,
                Instant::now() + Duration::from_secs(3),
                &|| false,
            );
            assert_eq!(result.unwrap_err(), expected.message());
            assert_eq!(
                session.cookies_expired(),
                expected == HelperError::CookiesExpired
            );
        }
    }
}
