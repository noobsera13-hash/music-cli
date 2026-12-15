use crossbeam_channel::{RecvTimeoutError, Sender, bounded};
use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use symphonia::core::io::MediaSource;

const MAX_LIVE_BUF: usize = 512 * 1024; // 512 KiB bounded ring for live radio
const CANCEL_POLL: Duration = Duration::from_millis(50);
const RADIO_IDLE_TIMEOUT: Duration = Duration::from_secs(12);

struct LiveBuffer {
    bytes: VecDeque<u8>,
    eof: bool,
    error: Option<io::Error>,
}

struct LiveShared {
    buf: Mutex<LiveBuffer>,
    closed: AtomicBool,
    agent: Mutex<Option<ureq::Agent>>,
    cancellation: Arc<AtomicBool>,
    cv: Condvar,
}

impl LiveShared {
    fn is_cancelled(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.cancellation.load(Ordering::Acquire)
    }
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "Радиопоток отменён")
}

/// Sequential MediaSource for live Internet Radio with ICY metadata stripping.
pub struct LiveIcySource {
    shared: Arc<LiveShared>,
    pub mime_hint: Option<String>,
}

impl LiveIcySource {
    pub(crate) fn open(
        url: String,
        title_tx: Option<Sender<String>>,
        cancellation: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let shared = Arc::new(LiveShared {
            buf: Mutex::new(LiveBuffer {
                bytes: VecDeque::with_capacity(64 * 1024),
                eof: false,
                error: None,
            }),
            closed: AtomicBool::new(false),
            agent: Mutex::new(None),
            cancellation,
            cv: Condvar::new(),
        });
        let shared_bg = shared.clone();
        let mut source = Self {
            shared,
            mime_hint: None,
        };
        let (ready_tx, ready_rx) = bounded(1);
        std::thread::Builder::new()
            .name("icy-radio-reader".into())
            .spawn(move || {
                let result = read_radio(&url, title_tx, ready_tx, &shared_bg);
                let mut buf = shared_bg.buf.lock().unwrap();
                buf.eof = true;
                buf.error = result.err();
                shared_bg.cv.notify_all();
            })
            .map_err(|e| format!("Не удалось запустить поток радио: {e}"))?;

        while !source.shared.is_cancelled() {
            match ready_rx.recv_timeout(CANCEL_POLL) {
                Ok(result) => {
                    source.mime_hint = result?;
                    return Ok(source);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("Поток радио завершился при подключении".into());
                }
            }
        }
        Err(cancelled().to_string())
    }
}

fn read_radio(
    url: &str,
    title_tx: Option<Sender<String>>,
    ready: Sender<Result<Option<String>, String>>,
    shared: &LiveShared,
) -> io::Result<()> {
    if shared.is_cancelled() {
        return Ok(());
    }
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .timeout_resolve(Some(Duration::from_secs(10)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(RADIO_IDLE_TIMEOUT))
        .timeout_per_read(Some(RADIO_IDLE_TIMEOUT))
        .timeout_per_write(Some(RADIO_IDLE_TIMEOUT))
        .user_agent("term-player/0.1")
        .build()
        .new_agent();
    {
        let mut slot = shared.agent.lock().unwrap();
        if shared.is_cancelled() {
            return Ok(());
        }
        *slot = Some(agent.clone());
    }
    let resp = match agent.get(url).header("Icy-MetaData", "1").call() {
        Ok(resp) => resp,
        Err(error) => {
            let message = crate::core::diagnostics::redact(&error.to_string());
            let _ = ready.send(Err(format!("Не удалось подключиться к радио: {message}")));
            return Ok(());
        }
    };
    let mime_hint = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).trim().to_ascii_lowercase());
    if shared.is_cancelled() || ready.send(Ok(mime_hint)).is_err() {
        return Ok(());
    }
    drop(ready);

    let metaint = resp
        .headers()
        .get("icy-metaint")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n > 0);
    let mut body = resp.into_body();
    let mut reader = body.as_reader();
    let mut chunk = [0u8; 8192];
    let mut bytes_until_meta = metaint.unwrap_or(usize::MAX);
    let mut meta_len_remaining = 0usize;
    let mut meta_buf = Vec::<u8>::new();
    let mut reading_meta_len = false;

    while !shared.is_cancelled() {
        let n = reader.read(&mut chunk).map_err(|error| {
            let message = crate::core::diagnostics::redact(&error.to_string());
            io::Error::new(error.kind(), format!("Ошибка чтения радио: {message}"))
        })?;
        if n == 0 || shared.is_cancelled() {
            break;
        }

        let mut audio_out = Vec::with_capacity(n);
        if let Some(mi) = metaint {
            let mut i = 0;
            while i < n {
                if reading_meta_len {
                    meta_len_remaining = (chunk[i] as usize) * 16;
                    meta_buf.clear();
                    reading_meta_len = false;
                    if meta_len_remaining == 0 {
                        bytes_until_meta = mi;
                    }
                    i += 1;
                } else if meta_len_remaining > 0 {
                    let take = (n - i).min(meta_len_remaining);
                    meta_buf.extend_from_slice(&chunk[i..i + take]);
                    i += take;
                    meta_len_remaining -= take;
                    if meta_len_remaining == 0 {
                        if let Some(title) = parse_icy_stream_title(&meta_buf)
                            && let Some(ref tx) = title_tx
                        {
                            let _ = tx.try_send(title);
                        }
                        bytes_until_meta = mi;
                    }
                } else {
                    let take = (n - i).min(bytes_until_meta);
                    audio_out.extend_from_slice(&chunk[i..i + take]);
                    i += take;
                    bytes_until_meta -= take;
                    if bytes_until_meta == 0 {
                        reading_meta_len = true;
                    }
                }
            }
        } else {
            audio_out.extend_from_slice(&chunk[..n]);
        }

        if !audio_out.is_empty() {
            let mut buf = shared.buf.lock().unwrap();
            while buf.bytes.len() > MAX_LIVE_BUF && !shared.is_cancelled() {
                (buf, _) = shared.cv.wait_timeout(buf, CANCEL_POLL).unwrap();
            }
            if shared.is_cancelled() {
                break;
            }
            buf.bytes.extend(audio_out);
            shared.cv.notify_all();
        }
    }
    Ok(())
}

impl Drop for LiveIcySource {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        if let Some(agent) = self.shared.agent.lock().unwrap().take() {
            agent.shutdown();
        }
        self.shared.cv.notify_all();
    }
}

impl Read for LiveIcySource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut guard = self.shared.buf.lock().unwrap();
        loop {
            if self.shared.is_cancelled() {
                return Err(cancelled());
            }
            if !guard.bytes.is_empty() {
                let n = guard.bytes.len().min(buf.len());
                for b in buf.iter_mut().take(n) {
                    *b = guard.bytes.pop_front().unwrap();
                }
                self.shared.cv.notify_all();
                return Ok(n);
            }
            if let Some(error) = guard.error.take() {
                return Err(error);
            }
            if guard.eof {
                return Ok(0);
            }
            (guard, _) = self.shared.cv.wait_timeout(guard, CANCEL_POLL).unwrap();
        }
    }
}

impl Seek for LiveIcySource {
    fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Live radio stream is not seekable",
        ))
    }
}

impl MediaSource for LiveIcySource {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

fn parse_icy_stream_title(raw: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(raw);
    let marker = "StreamTitle='";
    let start = s.find(marker)? + marker.len();
    let rest = &s[start..];
    let end = rest.find("';")?;
    let title = rest[..end].trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
    }
}
