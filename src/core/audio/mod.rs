pub mod decode;
#[cfg(windows)]
pub mod exclusive;
pub mod shared;

use crate::core::queue::QueueTransition;
use crate::core::stream::http_source::{HttpAudioError, HttpOpenOptions};
pub mod eq;
use crate::core::types::{
    AnalysisConsumer, AudioCommand, AudioEvent, OutputFormatInfo, OutputMode, Playable,
    PlaybackSnapshot, RequestId, SourceFormatInfo, TrackId, TrackSource, TransportState,
};
use crossbeam_channel::{Receiver, Sender, bounded};
use decode::{DecodeStep, TrackDecoder};
#[cfg(windows)]
use exclusive::ExclusiveOutput;
use ringbuf::HeapRb;
use ringbuf::traits::{Observer, Producer, Split};
use shared::{OutputSharedState, SharedOutput, TransitionStatus};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const BLOCK_FRAMES: usize = 256;
pub const MAX_CHANNELS: usize = 2;

#[allow(dead_code)]
#[derive(Clone)]
pub struct PcmBlock {
    pub generation: u64,
    pub track_id: TrackId,
    pub start_ms: u64,
    pub end_ms: u64,
    pub valid_frames: usize,
    pub is_track_start: bool,
    pub is_track_end: bool,
    pub transition: Option<QueueTransition>,
    pub samples: [f32; BLOCK_FRAMES * MAX_CHANNELS],
}

impl Default for PcmBlock {
    fn default() -> Self {
        Self {
            generation: 0,
            track_id: 0,
            start_ms: 0,
            end_ms: 0,
            valid_frames: 0,
            is_track_start: false,
            is_track_end: false,
            transition: None,
            samples: [0.0; BLOCK_FRAMES * MAX_CHANNELS],
        }
    }
}

enum ActiveOutput {
    Shared(SharedOutput),
    #[cfg(windows)]
    Exclusive(ExclusiveOutput),
    #[cfg(test)]
    Simulated(OutputFormatInfo, Option<Receiver<String>>),
}

impl ActiveOutput {
    fn info(&self) -> &OutputFormatInfo {
        match self {
            Self::Shared(s) => s.info(),
            #[cfg(windows)]
            Self::Exclusive(e) => e.info(),
            #[cfg(test)]
            Self::Simulated(info, _) => info,
        }
    }

    fn take_failure(&self) -> Option<String> {
        match self {
            Self::Shared(output) => output.take_failure(),
            #[cfg(windows)]
            Self::Exclusive(output) => output.take_failure(),
            #[cfg(test)]
            Self::Simulated(_, errors) => errors.as_ref()?.try_recv().ok(),
        }
    }
}

pub struct AudioEngine {
    pub cmd_tx: Sender<AudioCommand>,
    pub evt_rx: Receiver<AudioEvent>,
    shared_state: Arc<OutputSharedState>,
    snapshot_meta: Arc<std::sync::Mutex<SnapshotMeta>>,
    active_stream: Option<HttpOpenOptions>,
    _control_thread: Option<JoinHandle<()>>,
}

#[derive(Default, Clone)]
struct SnapshotMeta {
    duration_ms: Option<u64>,
    timings: Option<(Option<u128>, u128)>,
    output_format: Option<OutputFormatInfo>,
    source_format: Option<SourceFormatInfo>,
    seekable: bool,
    state: TransportState,
}

impl AudioEngine {
    pub fn start(
        initial_volume: f32,
        initial_device: Option<String>,
        initial_mode: OutputMode,
    ) -> Result<(Self, AnalysisConsumer, u32), String> {
        let (cmd_tx, cmd_rx) = bounded::<AudioCommand>(64);
        let (evt_tx, evt_rx) = bounded::<AudioEvent>(128);

        let shared_state = Arc::new(OutputSharedState::new(initial_volume));
        let snapshot_meta = Arc::new(std::sync::Mutex::new(SnapshotMeta::default()));
        let (opened, fallback) = select_output(
            initial_device.as_deref(),
            initial_mode,
            shared::list_output_devices,
            |name, mode| open_output_exact(name, mode, &shared_state),
        );
        let (output, prod, analysis_cons, out_rate) = match opened {
            Ok(OpenedOutput {
                output,
                pcm,
                analysis,
            }) => {
                let info = output.info().clone();
                let rate = info.sample_rate;
                snapshot_meta.lock().unwrap().output_format = Some(info);
                if let Some(reason) = fallback {
                    let _ = evt_tx.send(AudioEvent::Error {
                        message: format!(
                            "{reason} · выход переключён. Нажми O для выбора устройства"
                        ),
                        recoverable: true,
                    });
                }
                (Some(output), pcm, analysis, rate)
            }
            Err(reason) => {
                let (prod, _) = HeapRb::<PcmBlock>::new(96).split();
                let (_, analysis) = HeapRb::<(f32, f32)>::new(16384).split();
                let _ = evt_tx.send(AudioEvent::OutputUnavailable(reason));
                (None, prod, analysis, 48_000)
            }
        };

        let shared_clone = shared_state.clone();
        let meta_clone = snapshot_meta.clone();

        let handle = std::thread::Builder::new()
            .name("audio-control".into())
            .spawn(move || {
                run_control_loop(
                    cmd_rx,
                    evt_tx,
                    prod,
                    output,
                    shared_clone,
                    meta_clone,
                    open_output,
                );
            })
            .map_err(|e| format!("Не удалось запустить аудиопоток: {e}"))?;

        Ok((
            Self {
                cmd_tx,
                evt_rx,
                shared_state,
                snapshot_meta,
                active_stream: None,
                _control_thread: Some(handle),
            },
            analysis_cons,
            out_rate,
        ))
    }

    #[cfg(test)]
    pub(crate) fn for_test(volume: f32) -> (Self, Receiver<AudioCommand>, Sender<AudioEvent>) {
        let (cmd_tx, commands) = bounded(64);
        let (events, evt_rx) = bounded(128);
        let engine = Self {
            cmd_tx,
            evt_rx,
            shared_state: Arc::new(OutputSharedState::new(volume)),
            snapshot_meta: Arc::new(std::sync::Mutex::new(SnapshotMeta::default())),
            active_stream: None,
            _control_thread: None,
        };
        (engine, commands, events)
    }

    #[cfg(test)]
    pub(crate) fn for_stream_test() -> (Self, impl FnMut() -> Option<PcmBlock>) {
        use ringbuf::traits::Consumer;
        let (cmd_tx, cmd_rx) = bounded(64);
        let (evt_tx, evt_rx) = bounded(128);
        let shared_state = Arc::new(OutputSharedState::new(1.0));
        let snapshot_meta = Arc::new(std::sync::Mutex::new(SnapshotMeta::default()));
        let (pcm, mut output) = HeapRb::<PcmBlock>::new(16).split();
        let format = OutputFormatInfo {
            device_name: "Test".into(),
            sample_rate: 48_000,
            channels: 1,
            mode: OutputMode::Shared,
        };
        let shared = shared_state.clone();
        let meta = snapshot_meta.clone();
        let thread = std::thread::spawn(move || {
            run_control_loop(
                cmd_rx,
                evt_tx,
                pcm,
                Some(ActiveOutput::Simulated(format, None)),
                shared,
                meta,
                |_, _, _| Err("Test output".into()),
            );
        });
        let shared = shared_state.clone();
        let pull = move || {
            if shared.paused.load(Ordering::Acquire) {
                return None;
            }
            let generation = shared.active_generation.load(Ordering::Acquire);
            while let Some(block) = output.try_pop() {
                if block.generation != generation || !shared.accept_block(&block) {
                    continue;
                }
                if block.is_track_end {
                    shared
                        .ended_generation
                        .store(block.generation, Ordering::Release);
                } else {
                    shared
                        .current_track_id
                        .store(block.track_id, Ordering::Relaxed);
                    shared.position_ms.store(block.end_ms, Ordering::Release);
                }
                return Some(block);
            }
            None
        };
        (
            Self {
                cmd_tx,
                evt_rx,
                shared_state,
                snapshot_meta,
                active_stream: None,
                _control_thread: Some(thread),
            },
            pull,
        )
    }

    #[cfg(test)]
    pub(crate) fn set_test_state(&self, state: TransportState) {
        self.snapshot_meta.lock().unwrap().state = state;
    }

    pub fn set_queue_revision(&self, revision: u64) {
        self.shared_state.set_queue_revision(revision);
    }

    pub fn transition_consumed(&self, token: u64) -> bool {
        self.shared_state.transition_consumed(token)
    }

    #[cfg(test)]
    pub(crate) fn transition_armed(&self, token: u64) -> bool {
        matches!(
            self.shared_state.transition_status(token),
            TransitionStatus::Waiting
        )
    }

    pub fn open_timings(&self) -> Option<(Option<u128>, u128)> {
        self.snapshot_meta.lock().ok()?.timings
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        let meta = self
            .snapshot_meta
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default();
        let track_raw = self.shared_state.current_track_id.load(Ordering::Relaxed);
        PlaybackSnapshot {
            track_id: if track_raw == 0 {
                None
            } else {
                Some(track_raw)
            },
            generation: self.shared_state.active_generation.load(Ordering::Relaxed),
            position_ms: self.shared_state.position_ms.load(Ordering::Relaxed),
            duration_ms: meta.duration_ms,
            state: meta.state,
            volume: self.shared_state.volume_linear_ui(),
            underruns: self.shared_state.underruns.load(Ordering::Relaxed),
            output_format: meta.output_format,
            source_format: meta.source_format,
            seekable: meta.seekable,
        }
    }

    pub fn open(
        &mut self,
        playable: Playable,
        autoplay: bool,
        resume_ms: Option<u64>,
        request_id: RequestId,
        retry_initial_403: bool,
    ) {
        self.cancel_stream();
        self.active_stream = matches!(
            playable.source,
            TrackSource::LiveStream { .. } | TrackSource::HttpVod { .. }
        )
        .then(|| HttpOpenOptions::new(retry_initial_403));
        let _ = self.cmd_tx.send(AudioCommand::Open {
            playable,
            autoplay,
            resume_ms,
            request_id,
            stream_open: self.active_stream.clone(),
        });
    }

    pub(crate) fn cancel_stream(&mut self) {
        // A stalled decoder cannot drain the command queue until its read returns.
        if let Some(stream) = self.active_stream.take() {
            stream.interrupt();
        }
    }

    pub fn stop(&mut self) {
        self.cancel_stream();
        let _ = self.cmd_tx.send(AudioCommand::Stop);
    }

    pub fn shutdown(&mut self) {
        self.cancel_stream();
        let _ = self.cmd_tx.send(AudioCommand::Shutdown);
        if let Some(h) = self._control_thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct OpenedOutput {
    output: ActiveOutput,
    pcm: ringbuf::HeapProd<PcmBlock>,
    analysis: AnalysisConsumer,
}

fn select_output<T>(
    preferred: Option<&str>,
    mode: OutputMode,
    devices: impl FnOnce() -> Vec<String>,
    mut open: impl FnMut(Option<&str>, OutputMode) -> Result<T, String>,
) -> (Result<T, String>, Option<String>) {
    let mut first_error = None;
    let try_endpoint = |name,
                        open: &mut dyn FnMut(Option<&str>, OutputMode) -> Result<T, String>,
                        first_error: &mut Option<String>| {
        match open(name, mode) {
            Ok(output) => Some(output),
            Err(error) => {
                first_error.get_or_insert(error);
                if mode == OutputMode::Exclusive {
                    open(name, OutputMode::Shared).ok()
                } else {
                    None
                }
            }
        }
    };
    if let Some(name) = preferred
        && let Some(output) = try_endpoint(Some(name), &mut open, &mut first_error)
    {
        return (Ok(output), first_error);
    }
    if let Some(output) = try_endpoint(None, &mut open, &mut first_error) {
        return (Ok(output), first_error);
    }
    let devices = devices();
    for device in &devices {
        if Some(device.as_str()) != preferred
            && let Some(output) = try_endpoint(Some(device.as_str()), &mut open, &mut first_error)
        {
            return (Ok(output), first_error);
        }
    }
    let reason = first_error.unwrap_or_default();
    let message = if devices.is_empty() {
        format!("Нет устройств вывода · {reason}")
    } else {
        reason
    };
    (Err(message), None)
}

fn open_output(
    device_name: Option<&str>,
    mode: OutputMode,
    shared: &Arc<OutputSharedState>,
) -> Result<OpenedOutput, String> {
    if device_name.is_some() {
        return open_output_exact(device_name, mode, shared);
    }
    // Preserve the requested mode for manual switching. Automatic recovery
    // can separately retry in Shared when Exclusive is unavailable.
    let first = open_output_exact(None, mode, shared);
    if first.is_ok() {
        return first;
    }
    for device in shared::list_output_devices() {
        if let Ok(output) = open_output_exact(Some(&device), mode, shared) {
            return Ok(output);
        }
    }
    first
}

fn open_output_exact(
    device_name: Option<&str>,
    mode: OutputMode,
    shared: &Arc<OutputSharedState>,
) -> Result<OpenedOutput, String> {
    allocate_output(|consumer, analysis_producer| match mode {
        #[cfg(windows)]
        OutputMode::Exclusive => Ok(ActiveOutput::Exclusive(ExclusiveOutput::open_by_name(
            device_name,
            consumer,
            analysis_producer,
            shared.clone(),
        )?)),
        _ => Ok(ActiveOutput::Shared(SharedOutput::open_by_name(
            device_name,
            consumer,
            analysis_producer,
            shared.clone(),
        )?)),
    })
}

fn allocate_output(
    open: impl FnOnce(
        ringbuf::HeapCons<PcmBlock>,
        ringbuf::HeapProd<(f32, f32)>,
    ) -> Result<ActiveOutput, String>,
) -> Result<OpenedOutput, String> {
    let (pcm, consumer) = HeapRb::<PcmBlock>::new(96).split();
    let (analysis_producer, analysis) = HeapRb::<(f32, f32)>::new(16384).split();
    let output = open(consumer, analysis_producer)?;
    Ok(OpenedOutput {
        output,
        pcm,
        analysis,
    })
}

fn reconnect_track(
    playable: &Playable,
    format: &OutputFormatInfo,
    position: u64,
    icy_tx: Sender<String>,
    stream_open: Option<&HttpOpenOptions>,
) -> Result<(TrackDecoder, u64), decode::DecodeError> {
    let mut decoder = TrackDecoder::open_with_options(
        playable,
        format.sample_rate,
        format.channels,
        Some(icy_tx),
        stream_open,
    )?;
    let position = if position > 0 && decoder.capabilities().seekable {
        decoder.seek_ms(position)?
    } else {
        0
    };
    Ok((decoder, position))
}

fn run_control_loop(
    cmd_rx: Receiver<AudioCommand>,
    evt_tx: Sender<AudioEvent>,
    mut prod: ringbuf::HeapProd<PcmBlock>,
    initial_output: Option<ActiveOutput>,
    shared: Arc<OutputSharedState>,
    meta: Arc<std::sync::Mutex<SnapshotMeta>>,
    open_output: impl Fn(
        Option<&str>,
        OutputMode,
        &Arc<OutputSharedState>,
    ) -> Result<OpenedOutput, String>,
) {
    let mut out_info = initial_output
        .as_ref()
        .map(|output| output.info().clone())
        .unwrap_or(OutputFormatInfo {
            device_name: String::new(),
            sample_rate: 48_000,
            channels: 2,
            mode: OutputMode::Shared,
        });
    let mut output = initial_output;
    let mut current: Option<TrackDecoder> = None;
    let mut current_playable: Option<Playable> = None;
    let mut active_stream: Option<HttpOpenOptions> = None;
    let cancelled = |options: &Option<HttpOpenOptions>| {
        options
            .as_ref()
            .is_some_and(|options| options.cancel.load(Ordering::Acquire))
    };
    let mut primed: Option<(QueueTransition, Playable, TrackDecoder)> = None;
    let mut pending_transition: Option<(QueueTransition, Playable, TrackDecoder)> = None;
    let mut active_request_id = 0;
    let mut generation: u64 = 1;
    let mut playing = false;
    let mut active_track_id: Option<TrackId> = None;
    let mut last_reported_ended_gen: u64 = 0;
    let mut end_queued = false;
    let mut last_recovery: Option<Instant> = None;

    let (icy_tx, icy_rx) = bounded::<String>(16);

    let set_state = |state: TransportState,
                     meta: &Arc<std::sync::Mutex<SnapshotMeta>>,
                     evt_tx: &Sender<AudioEvent>| {
        if let Ok(mut m) = meta.lock() {
            if m.state == state {
                return;
            }
            m.state = state;
        }
        let _ = evt_tx.send(AudioEvent::TransportChanged(state));
    };

    loop {
        // Forward any ICY stream title updates from live radio
        while let Ok(title) = icy_rx.try_recv() {
            let _ = evt_tx.send(AudioEvent::StreamMetadata { title });
        }

        let mut pending_seek: Option<(u64, u64)> = None;
        let mut pending_vol: Option<f32> = None;
        let mut should_exit = false;

        let poll_timeout = if current.is_some() && playing {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(15)
        };

        let first_cmd = if pending_transition.is_some() {
            cmd_rx.recv_timeout(Duration::from_millis(1)).ok()
        } else if current.is_some() && playing && !end_queued && prod.vacant_len() > 4 {
            cmd_rx.try_recv().ok()
        } else {
            cmd_rx.recv_timeout(poll_timeout).ok()
        };

        let mut cmds = Vec::new();
        if let Some(c) = first_cmd {
            cmds.push(c);
            while let Ok(next) = cmd_rx.try_recv() {
                cmds.push(next);
            }
        }

        if let Some((transition, _, _)) = &pending_transition {
            match shared.transition_status(transition.token) {
                TransitionStatus::Consumed => {
                    let (transition, playable, decoder) = pending_transition.take().unwrap();
                    let capabilities = decoder.capabilities();
                    let source_format = decoder.source_format().clone();
                    active_track_id = Some(playable.track_id);
                    active_stream = None;
                    current_playable = Some(playable);
                    current = Some(decoder);
                    if let Ok(mut m) = meta.lock() {
                        m.duration_ms = capabilities.duration_ms;
                        m.source_format = Some(source_format.clone());
                        m.seekable = capabilities.seekable;
                    }
                    let _ = evt_tx.send(AudioEvent::TrackChanged {
                        transition,
                        track_id: active_track_id.unwrap(),
                        source_format,
                        capabilities,
                        generation,
                    });
                }
                TransitionStatus::Cancelled => pending_transition = None,
                TransitionStatus::Waiting => {}
            }
        }

        // A manual switch takes priority over an error from the output it replaces.
        if !cmds
            .iter()
            .any(|cmd| matches!(cmd, AudioCommand::SetDevice { .. }))
            && let Some(reason) = output.as_ref().and_then(ActiveOutput::take_failure)
        {
            cmds.push(AudioCommand::RecoverOutput(reason));
        }

        for cmd in cmds {
            match cmd {
                AudioCommand::Shutdown => {
                    shared.paused.store(true, Ordering::Release);
                    should_exit = true;
                    break;
                }
                AudioCommand::SetVolume(v) => {
                    pending_vol = Some(v.clamp(0.0, 1.0));
                }
                AudioCommand::SetEqualizer(settings) => {
                    shared
                        .eq_gains
                        .store(settings.packed_gains(), Ordering::Relaxed);
                }
                AudioCommand::SetPlaybackSpeed(speed) => {
                    shared.set_speed(speed);
                }
                AudioCommand::SetNormalizeLoudness(enabled) => {
                    shared.normalize_loudness.store(enabled, Ordering::Relaxed);
                }
                AudioCommand::SetCrossfadeSecs(secs) => {
                    shared
                        .crossfade_secs
                        .store(u32::from(secs.min(5)), Ordering::Relaxed);
                }
                AudioCommand::Seek {
                    target_ms,
                    request_id,
                } => {
                    pending_seek = Some((target_ms, request_id));
                }
                AudioCommand::SetPaused(p) => {
                    if output.is_none() {
                        continue;
                    }
                    playing = !p;
                    shared.paused.store(p, Ordering::Release);
                    if current.is_some() {
                        set_state(
                            if p {
                                TransportState::Paused
                            } else {
                                TransportState::Playing
                            },
                            &meta,
                            &evt_tx,
                        );
                    }
                }
                command @ (AudioCommand::SetDevice { .. } | AudioCommand::RecoverOutput(_)) => {
                    let (request_id, device_name, mode, reason) = match command {
                        AudioCommand::SetDevice {
                            request_id,
                            device_name,
                            mode,
                        } => (Some(request_id), device_name, mode, None),
                        AudioCommand::RecoverOutput(reason) => {
                            (None, None, out_info.mode, Some(reason))
                        }
                        _ => unreachable!(),
                    };
                    let was_paused = shared.paused.swap(true, Ordering::AcqRel);
                    let mut released = false;
                    let mut opened = if reason.is_some() {
                        drop(output.take());
                        released = true;
                        if last_recovery.is_some_and(|last| last.elapsed() < Duration::from_secs(2))
                        {
                            Err("Аудиовыход повторно отключился".into())
                        } else {
                            last_recovery = Some(Instant::now());
                            open_output(None, mode, &shared).or_else(|error| {
                                if mode == OutputMode::Shared {
                                    Err(error)
                                } else {
                                    open_output(None, OutputMode::Shared, &shared)
                                }
                            })
                        }
                    } else {
                        open_output(device_name.as_deref(), mode, &shared)
                    };
                    let mut resume_ms = shared.position_ms.load(Ordering::Acquire);

                    // Exclusive WASAPI can require the current client to release the endpoint.
                    // Try opening alongside it first, so an unavailable endpoint usually leaves
                    // the old stream and its buffered PCM intact.
                    if cfg!(windows)
                        && opened.is_err()
                        && output.is_some()
                        && (mode == OutputMode::Exclusive || out_info.mode == OutputMode::Exclusive)
                        && device_name
                            .as_ref()
                            .is_none_or(|name| *name == out_info.device_name)
                    {
                        drop(output.take());
                        resume_ms = shared.position_ms.load(Ordering::Acquire);
                        opened = open_output(device_name.as_deref(), mode, &shared);
                        released = true;
                    }

                    let playing_track = current_playable.as_ref().filter(|_| {
                        !cancelled(&active_stream)
                            && shared.ended_generation.load(Ordering::Acquire) != generation
                            && (current.is_some() || playing)
                    });
                    let switched = opened.and_then(|opened| {
                        let resumed = playing_track
                            .map(|playable| {
                                reconnect_track(
                                    playable,
                                    opened.output.info(),
                                    resume_ms,
                                    icy_tx.clone(),
                                    active_stream.as_ref(),
                                )
                            })
                            .transpose();
                        match resumed {
                            _ if cancelled(&active_stream) => Ok((opened, None, None)),
                            Ok(resumed) => Ok((opened, resumed, None)),
                            Err(error) if reason.is_some() => Ok((opened, None, Some(error))),
                            Err(error) => Err(format!("Не удалось восстановить трек: {error}")),
                        }
                    });

                    match switched {
                        Ok((opened, resumed, source_error)) => {
                            // Drop the old callback before changing its generation or position.
                            out_info = opened.output.info().clone();
                            drop(output.replace(opened.output));
                            prod = opened.pcm;
                            let ended = shared.ended_generation.load(Ordering::Acquire)
                                == generation
                                && last_reported_ended_gen != generation;
                            generation += 1;
                            if ended {
                                shared.ended_generation.store(generation, Ordering::Release);
                            }
                            shared
                                .active_generation
                                .store(generation, Ordering::Release);
                            primed = None;
                            pending_transition = None;
                            end_queued = ended;
                            let mut restarted_vod = false;
                            if let Some((decoder, position)) = resumed {
                                let caps = decoder.capabilities();
                                restarted_vod = resume_ms > 0
                                    && !caps.seekable
                                    && playing_track.is_some_and(|p| {
                                        matches!(p.source, TrackSource::HttpVod { .. })
                                    });
                                if let Ok(mut m) = meta.lock() {
                                    m.seekable = caps.seekable;
                                    m.duration_ms = caps.duration_ms;
                                    m.source_format = Some(decoder.source_format().clone());
                                }
                                current = Some(decoder);
                                shared.position_ms.store(position, Ordering::Release);
                            }
                            if let Ok(mut m) = meta.lock() {
                                m.output_format = Some(out_info.clone());
                            }
                            shared
                                .paused
                                .store(was_paused || source_error.is_some(), Ordering::Release);
                            if let Some(request_id) = request_id {
                                last_recovery = None;
                                let _ = evt_tx.send(AudioEvent::DeviceConfirmed {
                                    request_id,
                                    format: out_info.clone(),
                                    analysis: opened.analysis,
                                });
                            } else if let Some(reason) = reason {
                                let _ = evt_tx.send(AudioEvent::OutputRecovered {
                                    format: out_info.clone(),
                                    analysis: opened.analysis,
                                    reason,
                                });
                            }
                            if let Some(error) = source_error {
                                report_source_error(
                                    &evt_tx,
                                    error,
                                    active_request_id,
                                    active_track_id.unwrap_or(0),
                                    resume_ms,
                                    playing,
                                );
                                current = None;
                                playing = false;
                                set_state(TransportState::Stopped, &meta, &evt_tx);
                            }
                            if restarted_vod {
                                let _ = evt_tx.send(AudioEvent::Error {
                                    message:
                                        "Поток не поддерживает перемотку и воспроизводится с начала"
                                            .into(),
                                    recoverable: true,
                                });
                            }
                        }
                        Err(mut message) => {
                            let mut analysis = None;
                            if released && reason.is_none() {
                                match open_output(
                                    Some(&out_info.device_name),
                                    out_info.mode,
                                    &shared,
                                ) {
                                    Ok(restored) => {
                                        out_info = restored.output.info().clone();
                                        prod = restored.pcm;
                                        output = Some(restored.output);
                                        analysis = Some(restored.analysis);
                                        end_queued = false;
                                        primed = None;
                                        pending_transition = None;
                                        generation += 1;
                                        shared
                                            .active_generation
                                            .store(generation, Ordering::Release);
                                        if let Some(decoder) = current.as_mut()
                                            && decoder.capabilities().seekable
                                        {
                                            match decoder.seek_ms(resume_ms) {
                                                Ok(position) => shared
                                                    .position_ms
                                                    .store(position, Ordering::Release),
                                                Err(error) => message.push_str(&format!(
                                                    " · позиция трека: {error}"
                                                )),
                                            }
                                        }
                                    }
                                    Err(error) => {
                                        message.push_str(&format!(
                                            " · прежний выход недоступен: {error}"
                                        ));
                                    }
                                }
                            }
                            let active = output.as_ref().map(|output| output.info().clone());
                            if let Ok(mut m) = meta.lock() {
                                m.output_format = active.clone();
                            }
                            shared
                                .paused
                                .store(was_paused || active.is_none(), Ordering::Release);
                            if active.is_none() {
                                playing = false;
                                primed = None;
                                pending_transition = None;
                                end_queued = false;
                                if current.is_some() {
                                    set_state(TransportState::Paused, &meta, &evt_tx);
                                }
                            }
                            if let Some(request_id) = request_id {
                                let _ = evt_tx.send(AudioEvent::DeviceFailed {
                                    request_id,
                                    active,
                                    analysis,
                                    message,
                                });
                            } else if let Some(reason) = reason {
                                let _ = evt_tx.send(AudioEvent::OutputUnavailable(format!(
                                    "{reason} · {message}"
                                )));
                            }
                        }
                    }
                }
                AudioCommand::Stop => {
                    generation += 1;
                    shared
                        .active_generation
                        .store(generation, Ordering::Release);
                    shared.paused.store(true, Ordering::Release);
                    shared.current_track_id.store(0, Ordering::Release);
                    shared.position_ms.store(0, Ordering::Release);
                    current = None;
                    current_playable = None;
                    active_stream = None;
                    primed = None;
                    pending_transition = None;
                    end_queued = false;
                    active_track_id = None;
                    playing = false;
                    if let Ok(mut m) = meta.lock() {
                        m.duration_ms = None;
                        m.source_format = None;
                        m.seekable = false;
                    }
                    set_state(TransportState::Stopped, &meta, &evt_tx);
                }
                AudioCommand::PrimeNext {
                    playable,
                    transition,
                } => {
                    primed = None;
                    if let (Some(p), Some(transition)) = (playable, transition)
                        && transition.queue_revision == shared.current_queue_revision()
                        && matches!(p.source, crate::core::types::TrackSource::Local(_))
                        && let Ok(dec) =
                            TrackDecoder::open(&p, out_info.sample_rate, out_info.channels, None)
                    {
                        primed = Some((transition, p, dec));
                    }
                }
                AudioCommand::Open {
                    playable,
                    autoplay,
                    resume_ms,
                    request_id,
                    stream_open,
                } => {
                    if cancelled(&stream_open) {
                        continue;
                    }
                    active_stream = stream_open;
                    pending_seek = None;
                    active_request_id = request_id;
                    pending_transition = None;
                    end_queued = false;
                    generation += 1;
                    shared
                        .active_generation
                        .store(generation, Ordering::Release);
                    shared.paused.store(true, Ordering::Release);
                    primed = None;
                    set_state(TransportState::Buffering, &meta, &evt_tx);
                    if let Ok(mut meta) = meta.lock() {
                        meta.timings = None;
                    }

                    let opened = TrackDecoder::open_with_options(
                        &playable,
                        out_info.sample_rate,
                        out_info.channels,
                        Some(icy_tx.clone()),
                        active_stream.as_ref(),
                    )
                    .and_then(|mut decoder| {
                        let decode_started = Instant::now();
                        let position = if let Some(target) = resume_ms
                            && decoder.capabilities().seekable
                        {
                            decoder.seek_ms(target)?
                        } else {
                            0
                        };
                        for _ in 0..16 {
                            if output.is_none() || prod.vacant_len() == 0 {
                                break;
                            }
                            match decoder.next_block(generation) {
                                DecodeStep::Block(block) => {
                                    let _ = prod.try_push(block);
                                }
                                DecodeStep::Eof => break,
                                DecodeStep::Error(error) => return Err(error),
                            }
                        }
                        if let Ok(mut meta) = meta.lock() {
                            meta.timings = Some((
                                decoder.http_open_ms,
                                decoder.decode_ms + decode_started.elapsed().as_millis(),
                            ));
                        }
                        Ok((decoder, position))
                    });
                    if cancelled(&active_stream) {
                        current = None;
                        current_playable = None;
                        continue;
                    }
                    match opened {
                        Ok((dec, position)) => {
                            let caps = dec.capabilities();
                            let src_fmt = dec.source_format().clone();
                            active_track_id = Some(playable.track_id);
                            current_playable = Some(playable.clone());
                            shared
                                .current_track_id
                                .store(playable.track_id, Ordering::Release);
                            shared.position_ms.store(position, Ordering::Release);
                            if let Ok(mut m) = meta.lock() {
                                m.duration_ms = caps.duration_ms;
                                m.source_format = Some(src_fmt.clone());
                                m.seekable = caps.seekable;
                            }
                            current = Some(dec);

                            playing = autoplay && output.is_some();
                            shared.paused.store(!playing, Ordering::Release);
                            let _ = evt_tx.send(AudioEvent::Opened {
                                track_id: playable.track_id,
                                capabilities: caps,
                                source_format: src_fmt,
                                generation,
                                request_id,
                            });
                            set_state(
                                if playing {
                                    TransportState::Playing
                                } else {
                                    TransportState::Paused
                                },
                                &meta,
                                &evt_tx,
                            );
                        }
                        Err(e) => {
                            current = None;
                            current_playable = None;
                            active_track_id = None;
                            playing = false;
                            set_state(TransportState::Stopped, &meta, &evt_tx);
                            report_source_error(
                                &evt_tx,
                                e,
                                request_id,
                                playable.track_id,
                                resume_ms.unwrap_or(0),
                                autoplay,
                            );
                        }
                    }
                }
            }
        }

        if should_exit {
            break;
        }

        if let Some(v) = pending_vol {
            shared.set_volume(v);
        }

        if let Some((target_ms, request_id)) = pending_seek
            && let Some(dec) = current.as_mut()
        {
            pending_transition = None;
            primed = None;
            end_queued = false;
            generation += 1;
            shared
                .active_generation
                .store(generation, Ordering::Release);
            match dec.seek_ms(target_ms) {
                _ if cancelled(&active_stream) => {
                    current = None;
                    current_playable = None;
                    continue;
                }
                Ok(actual_ms) => {
                    shared.position_ms.store(actual_ms, Ordering::Release);
                    let _ = evt_tx.send(AudioEvent::SeekCompleted {
                        request_id,
                        actual_ms,
                    });
                }
                Err(e) => {
                    let source_failed = matches!(&e, decode::DecodeError::Http(_));
                    report_source_error(
                        &evt_tx,
                        e,
                        active_request_id,
                        active_track_id.unwrap_or(0),
                        shared.position_ms.load(Ordering::Acquire),
                        playing,
                    );
                    if source_failed {
                        current = None;
                        playing = false;
                        shared.paused.store(true, Ordering::Release);
                        set_state(TransportState::Stopped, &meta, &evt_tx);
                    }
                }
            }
        }

        let ended_gen = shared.ended_generation.load(Ordering::Acquire);
        if ended_gen == generation && ended_gen != last_reported_ended_gen {
            last_reported_ended_gen = ended_gen;
            current = None;
            end_queued = false;
            if let Some(tid) = active_track_id {
                playing = false;
                shared.paused.store(true, Ordering::Release);
                set_state(TransportState::Stopped, &meta, &evt_tx);
                let _ = evt_tx.send(AudioEvent::Ended {
                    track_id: tid,
                    request_id: active_request_id,
                });
            }
        }

        if output.is_some() && current.is_some() && pending_transition.is_none() && !end_queued {
            let mut pushed = 0;
            while prod.vacant_len() > 0 && pushed < 8 {
                let step = match current.as_mut() {
                    Some(d) => d.next_block(generation),
                    None => break,
                };
                if cancelled(&active_stream) {
                    current = None;
                    current_playable = None;
                    break;
                }
                match step {
                    DecodeStep::Block(b) => {
                        if prod.try_push(b).is_err() {
                            break;
                        }
                        pushed += 1;
                    }
                    DecodeStep::Eof => {
                        if let Some((transition, playable, mut decoder)) = primed.take()
                            && let DecodeStep::Block(mut block) = decoder.next_block(generation)
                            && shared.arm_transition(transition)
                        {
                            block.transition = Some(transition);
                            let _ = prod.try_push(block);
                            pending_transition = Some((transition, playable, decoder));
                        } else {
                            let eof_block = PcmBlock {
                                generation,
                                track_id: active_track_id.unwrap_or(0),
                                is_track_end: true,
                                ..PcmBlock::default()
                            };
                            let _ = prod.try_push(eof_block);
                            end_queued = true;
                        }
                        break;
                    }
                    DecodeStep::Error(e) => {
                        let autoplay = playing;
                        playing = false;
                        shared.paused.store(true, Ordering::Release);
                        let position_ms = shared.position_ms.load(Ordering::Acquire);
                        set_state(TransportState::Stopped, &meta, &evt_tx);
                        report_source_error(
                            &evt_tx,
                            e,
                            active_request_id,
                            active_track_id.unwrap_or(0),
                            position_ms,
                            autoplay,
                        );
                        current = None;
                        break;
                    }
                }
            }
        }
    }
}

fn report_source_error(
    events: &Sender<AudioEvent>,
    error: decode::DecodeError,
    request_id: u64,
    track_id: TrackId,
    position_ms: u64,
    autoplay: bool,
) {
    if !matches!(error, decode::DecodeError::Http(HttpAudioError::Cancelled)) {
        let _ = events.send(AudioEvent::SourceFailed {
            error,
            request_id,
            track_id,
            position_ms,
            autoplay,
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn startup_uses_preferred_then_default_then_first_working_endpoint() {
        let mut calls = Vec::new();
        let (output, warning) = super::select_output(
            Some("missing DAC"),
            super::OutputMode::Shared,
            || vec!["broken DAC".into(), "working DAC".into(), "other".into()],
            |name, _| {
                calls.push(name.map(str::to_owned));
                match name {
                    Some("working DAC") => Ok("working DAC"),
                    _ => Err("device disconnected".into()),
                }
            },
        );
        assert_eq!(output.unwrap(), "working DAC");
        assert_eq!(warning.as_deref(), Some("device disconnected"));
        assert_eq!(
            calls,
            [
                Some("missing DAC".into()),
                None,
                Some("broken DAC".into()),
                Some("working DAC".into())
            ]
        );
    }

    #[test]
    fn startup_survives_no_devices_and_reports_the_error() {
        let (output, _) =
            super::select_output(None, super::OutputMode::Shared, Vec::new, |_, _| {
                Err::<(), _>("unavailable".into())
            });
        assert!(output.unwrap_err().contains("Нет устройств вывода"));
    }

    use super::*;
    use crate::core::fft::{AudioAnalyzer, FFT_SIZE};
    use crate::core::library::tests::TestLibrary;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    fn simulated_output(
        device: Option<&str>,
        mode: OutputMode,
        _shared: &Arc<OutputSharedState>,
    ) -> Result<OpenedOutput, String> {
        let (device_name, sample_rate) = match device {
            Some("USB DAC") => ("USB DAC", 96_000),
            None => ("Default", 48_000),
            _ => return Err("нет такого устройства".into()),
        };
        allocate_output(|_, mut producer| {
            for i in 0..FFT_SIZE {
                let t = i as f32 / sample_rate as f32;
                let sample = (std::f32::consts::TAU * 1300.0 * t).sin() * 0.6;
                producer.try_push((sample, sample)).unwrap();
            }
            Ok(ActiveOutput::Simulated(
                OutputFormatInfo {
                    device_name: device_name.into(),
                    sample_rate,
                    channels: 2,
                    mode,
                },
                None,
            ))
        })
    }

    fn strongest_band(analysis: &mut AudioAnalyzer) -> usize {
        let frame = analysis.update(0.1, true);
        assert!(frame.energy > 0.01);
        frame
            .bands
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .unwrap()
            .0
    }

    #[test]
    fn control_loop_reports_actual_output_and_hands_off_its_analysis_ring() {
        let (cmd_tx, cmd_rx) = bounded(8);
        let (evt_tx, evt_rx) = bounded(8);
        let shared = Arc::new(OutputSharedState::new(0.8));
        let meta = Arc::new(std::sync::Mutex::new(SnapshotMeta::default()));
        let initial = simulated_output(None, OutputMode::Shared, &shared).unwrap();
        let initial_band = strongest_band(&mut AudioAnalyzer::new(initial.analysis, 48_000));

        let worker = std::thread::spawn(move || {
            run_control_loop(
                cmd_rx,
                evt_tx,
                initial.pcm,
                Some(initial.output),
                shared,
                meta,
                simulated_output,
            );
        });
        cmd_tx
            .send(AudioCommand::SetDevice {
                request_id: 17,
                device_name: Some("USB DAC".into()),
                mode: OutputMode::Exclusive,
            })
            .unwrap();
        let AudioEvent::DeviceConfirmed {
            request_id,
            format,
            analysis,
        } = evt_rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("expected confirmation");
        };
        assert_eq!(request_id, 17);
        assert_eq!(format.device_name, "USB DAC");
        assert_eq!(format.mode, OutputMode::Exclusive);
        assert_eq!(format.sample_rate, 96_000);
        let new_band = strongest_band(&mut AudioAnalyzer::new(analysis, format.sample_rate));
        assert!(
            initial_band.abs_diff(new_band) <= 1,
            "{initial_band} vs {new_band}"
        );

        cmd_tx
            .send(AudioCommand::SetDevice {
                request_id: 18,
                device_name: Some("missing".into()),
                mode: OutputMode::Shared,
            })
            .unwrap();
        let AudioEvent::DeviceFailed {
            request_id,
            active: Some(active),
            analysis: None,
            message,
        } = evt_rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("expected failure with the unchanged active output");
        };
        assert_eq!(request_id, 18);
        assert_eq!(active.device_name, format.device_name);
        assert_eq!(active.mode, format.mode);
        assert_eq!(active.sample_rate, format.sample_rate);
        assert!(message.contains("нет такого устройства"));

        cmd_tx.send(AudioCommand::Shutdown).unwrap();
        worker.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn exclusive_failure_on_current_endpoint_restores_previous_output_and_fft() {
        let (cmd_tx, cmd_rx) = bounded(8);
        let (evt_tx, evt_rx) = bounded(8);
        let shared = Arc::new(OutputSharedState::new(0.8));
        let meta = Arc::new(std::sync::Mutex::new(SnapshotMeta::default()));
        let initial = simulated_output(None, OutputMode::Shared, &shared).unwrap();
        let initial_format = initial.output.info().clone();
        let worker = std::thread::spawn(move || {
            run_control_loop(
                cmd_rx,
                evt_tx,
                initial.pcm,
                Some(initial.output),
                shared,
                meta,
                |device, mode, shared| {
                    assert_eq!(device, Some("Default"));
                    if mode == OutputMode::Exclusive {
                        Err("Exclusive недоступен".into())
                    } else {
                        simulated_output(None, mode, shared)
                    }
                },
            );
        });
        cmd_tx
            .send(AudioCommand::SetDevice {
                request_id: 31,
                device_name: Some("Default".into()),
                mode: OutputMode::Exclusive,
            })
            .unwrap();
        let AudioEvent::DeviceFailed {
            request_id,
            active: Some(active),
            analysis: Some(analysis),
            message,
        } = evt_rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("expected confirmation of the restored stream in the failure event")
        };
        assert_eq!(request_id, 31);
        assert_eq!(active.device_name, initial_format.device_name);
        assert_eq!(active.mode, initial_format.mode);
        assert_eq!(active.sample_rate, initial_format.sample_rate);
        assert!(message.contains("Exclusive недоступен"));
        strongest_band(&mut AudioAnalyzer::new(analysis, active.sample_rate));
        cmd_tx.send(AudioCommand::Shutdown).unwrap();
        worker.join().unwrap();
    }

    fn wave_fixture() -> Vec<u8> {
        let samples = 48_000 * 2;
        let size = (samples * 2) as u32;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + size).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes()); // Linear PCM
        wav.extend(1u16.to_le_bytes()); // Mono
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(96_000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(size.to_le_bytes());
        for index in 0..samples {
            let value: i16 = if index < samples / 2 { -12_000 } else { 12_000 };
            wav.extend(value.to_le_bytes());
        }
        wav
    }

    #[test]
    fn output_loss_recovers_on_the_default_or_pauses_for_manual_selection() {
        let path = std::env::temp_dir().join(format!("music-cli-dac-{}.wav", std::process::id()));
        std::fs::write(&path, wave_fixture()).unwrap();

        for (autoplay, default_available) in [(true, true), (false, true), (true, false)] {
            let (cmd_tx, cmd_rx) = bounded(8);
            let (evt_tx, evt_rx) = bounded(16);
            let (failure_tx, failure_rx) = bounded(1);
            let shared = Arc::new(OutputSharedState::new(1.0));
            let meta = Arc::new(std::sync::Mutex::new(SnapshotMeta::default()));
            let mut initial =
                simulated_output(Some("USB DAC"), OutputMode::Shared, &shared).unwrap();
            let ActiveOutput::Simulated(_, errors) = &mut initial.output else {
                unreachable!()
            };
            *errors = Some(failure_rx);
            let worker = std::thread::spawn({
                let shared = shared.clone();
                let meta = meta.clone();
                move || {
                    run_control_loop(
                        cmd_rx,
                        evt_tx,
                        initial.pcm,
                        Some(initial.output),
                        shared,
                        meta,
                        |device, mode, shared| {
                            if device.is_none() && !default_available {
                                return Err("нет системного выхода".into());
                            }
                            simulated_output(device, mode, shared)
                        },
                    );
                }
            });
            let playing_state = if autoplay {
                TransportState::Playing
            } else {
                TransportState::Paused
            };
            let wait = |predicate: fn(&AudioEvent) -> bool| {
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    let event = evt_rx.recv_deadline(deadline).unwrap();
                    if predicate(&event) {
                        break event;
                    }
                }
            };
            cmd_tx
                .send(AudioCommand::Open {
                    playable: Playable {
                        track_id: 7,
                        source: TrackSource::Local(path.clone()),
                        title: "fixture".into(),
                        artist: String::new(),
                        duration_ms: Some(2000),
                    },
                    autoplay,
                    resume_ms: Some(1200),
                    request_id: 9,
                    stream_open: None,
                })
                .unwrap();
            assert!(matches!(
                evt_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                AudioEvent::TransportChanged(TransportState::Buffering)
            ));
            assert!(matches!(
                evt_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                AudioEvent::Opened { .. }
            ));
            assert!(
                matches!(evt_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                AudioEvent::TransportChanged(state) if state == playing_state)
            );
            let generation = shared.active_generation.load(Ordering::Acquire);
            failure_tx.send("DAC отключён".into()).unwrap();

            if default_available {
                let AudioEvent::OutputRecovered {
                    format,
                    analysis,
                    reason,
                } = wait(|event| matches!(event, AudioEvent::OutputRecovered { .. }))
                else {
                    unreachable!()
                };
                assert_eq!(format.device_name, "Default");
                assert_eq!(reason, "DAC отключён");
                strongest_band(&mut AudioAnalyzer::new(analysis, format.sample_rate));
                assert_eq!(meta.lock().unwrap().state, playing_state);
                assert_eq!(shared.paused.load(Ordering::Acquire), !autoplay);
            } else {
                let AudioEvent::OutputUnavailable(reason) =
                    wait(|event| matches!(event, AudioEvent::OutputUnavailable(_)))
                else {
                    unreachable!()
                };
                assert!(reason.contains("нет системного выхода"));
                assert!(meta.lock().unwrap().output_format.is_none());
                assert_eq!(meta.lock().unwrap().state, TransportState::Paused);
                assert!(shared.paused.load(Ordering::Acquire));
                cmd_tx.send(AudioCommand::SetPaused(false)).unwrap();
                cmd_tx
                    .send(AudioCommand::SetDevice {
                        request_id: 10,
                        device_name: Some("USB DAC".into()),
                        mode: OutputMode::Shared,
                    })
                    .unwrap();
                wait(|event| matches!(event, AudioEvent::DeviceConfirmed { request_id: 10, .. }));
                assert_eq!(meta.lock().unwrap().state, TransportState::Paused);
                assert!(shared.paused.load(Ordering::Acquire));
                cmd_tx.send(AudioCommand::SetPaused(false)).unwrap();
                wait(|event| {
                    matches!(event, AudioEvent::TransportChanged(TransportState::Playing))
                });
            }
            assert_eq!(shared.position_ms.load(Ordering::Acquire), 1200);
            assert_eq!(shared.current_track_id.load(Ordering::Acquire), 7);
            assert!(shared.active_generation.load(Ordering::Acquire) > generation);
            cmd_tx.send(AudioCommand::Shutdown).unwrap();
            worker.join().unwrap();
        }

        std::fs::remove_file(path).unwrap();
    }

    fn stalled_stream(
        live: bool,
        audio: Option<Vec<u8>>,
    ) -> (Playable, Receiver<()>, Sender<()>, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/radio", listener.local_addr().unwrap());
        let (ready, ready_rx) = bounded(1);
        let (release, release_rx) = bounded::<()>(0);
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            for line in BufReader::new(&mut socket).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            if let Some(audio) = audio {
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\n\r\n")
                    .unwrap();
                socket.write_all(&audio).unwrap();
            }
            ready.send(()).unwrap();
            // Keep the connection open until the assertion has run, with a fallback
            // deadline so a regression cannot leave the test blocked forever.
            let _ = release_rx.recv_timeout(Duration::from_secs(8));
        });
        let source = if live {
            TrackSource::LiveStream {
                url,
                station_name: "Fixture Radio".into(),
                station_uuid: None,
            }
        } else {
            TrackSource::HttpVod {
                url,
                ext: "wav".into(),
                headers: Vec::new(),
                cover_url: None,
            }
        };
        let stream = Playable {
            track_id: 1,
            source,
            title: "Fixture Stream".into(),
            artist: String::new(),
            duration_ms: None,
        };
        (stream, ready_rx, release, worker)
    }

    #[test]
    fn stalled_radio_can_switch_to_a_local_track_after_playing() {
        switch_from_stalled_stream(true);
    }

    #[test]
    fn stalled_http_track_can_switch_to_a_local_track_after_playing() {
        switch_from_stalled_stream(false);
    }

    fn switch_from_stalled_stream(live: bool) {
        let fixture = TestLibrary::new();
        let wave = wave_fixture();
        let path = fixture.file("replacement.wav", &wave);
        let track = crate::core::library::inspect_file(&path, &Default::default()).unwrap();
        let local = Playable::from(&track);
        let local_id = local.track_id;

        let (mut engine, mut pull) = AudioEngine::for_stream_test();
        let (stream, sent, hold_open, server) =
            stalled_stream(live, Some(wave[..44 + 96_000].to_vec()));
        engine.open(stream, true, None, 1, false);
        let timeout = Duration::from_secs(3);
        sent.recv_timeout(timeout).unwrap();
        let playback_deadline = Instant::now() + timeout;
        loop {
            if let Some(block) = pull() {
                assert_eq!(block.track_id, 1);
                if block.end_ms >= 900 {
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(Instant::now() < playback_deadline, "stream never played");
        }

        // Let the decoder reach a blocking read on the incomplete WAV.
        std::thread::sleep(Duration::from_millis(50));
        engine.open(local, true, None, 2, false);
        let switch_deadline = Instant::now() + Duration::from_secs(1);
        while !pull().is_some_and(|block| block.track_id == local_id) {
            assert!(Instant::now() < switch_deadline, "local track never played");
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(hold_open);
        server.join().unwrap();
    }

    #[test]
    fn stalled_radio_can_shutdown_before_headers_or_audio() {
        shutdown_stalled_stream(true);
    }

    #[test]
    fn stalled_http_track_can_shutdown_before_headers_or_audio() {
        shutdown_stalled_stream(false);
    }

    fn shutdown_stalled_stream(live: bool) {
        for audio in [None, Some(Vec::new())] {
            let (mut engine, _) = AudioEngine::for_stream_test();
            let (stream, sent, hold_open, server) = stalled_stream(live, audio);
            engine.open(stream, true, None, 1, false);
            let timeout = Duration::from_secs(3);
            sent.recv_timeout(timeout).unwrap();
            std::thread::sleep(Duration::from_millis(50));

            let start = Instant::now();
            engine.shutdown();
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "shutdown waited for the server"
            );
            drop(hold_open);
            server.join().unwrap();
        }
    }

    #[test]
    fn reconnect_seeks_range_vod_and_restarts_vod_without_range() {
        for seekable in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/fixture.wav", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    request.push_str(&line);
                }
                assert!(request.to_ascii_lowercase().contains("range: bytes=0-"));
                let body = wave_fixture();
                let status = if seekable {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                )
                .unwrap();
                if seekable {
                    write!(
                        stream,
                        "Content-Range: bytes 0-{}/{}\r\n",
                        body.len() - 1,
                        body.len()
                    )
                    .unwrap();
                }
                stream.write_all(b"\r\n").unwrap();
                stream.write_all(&body).unwrap();
            });
            let playable = Playable {
                track_id: 1,
                source: TrackSource::HttpVod {
                    url,
                    ext: "wav".into(),
                    headers: Vec::new(),
                    cover_url: None,
                },
                title: "fixture".into(),
                artist: String::new(),
                duration_ms: Some(2000),
            };
            let format = OutputFormatInfo {
                device_name: "New output".into(),
                sample_rate: 48_000,
                channels: 1,
                mode: OutputMode::Shared,
            };
            let (icy_tx, _) = bounded(1);
            let (mut decoder, position) =
                reconnect_track(&playable, &format, 1500, icy_tx, None).unwrap();
            assert_eq!(decoder.capabilities().seekable, seekable);
            assert_eq!(position, if seekable { 1500 } else { 0 });
            let DecodeStep::Block(block) = decoder.next_block(2) else {
                panic!("expected PCM after reconnect");
            };
            assert_eq!(block.start_ms, position);
            assert_eq!(block.samples[0].is_sign_positive(), seekable);
            server.join().unwrap();
        }
    }
}
