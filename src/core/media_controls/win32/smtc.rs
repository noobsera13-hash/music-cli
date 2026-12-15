use super::super::{Command, Events, PlaybackStatus, Snapshot};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::StorageFile;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{
    ISystemMediaTransportControlsInterop, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::core::{HSTRING, Result, factory};

pub(super) struct Apartment;

impl Apartment {
    pub fn initialize() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

pub(super) struct Smtc {
    controls: SystemMediaTransportControls,
    button_token: Option<i64>,
    position_token: Option<i64>,
    timeline_state: Arc<Mutex<Option<Snapshot>>>,
    applied: Option<Snapshot>,
    last_timeline: Instant,
}

impl Smtc {
    pub fn new(window: windows_sys::Win32::Foundation::HWND, events: &Events) -> Result<Self> {
        let interop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        // SMTC requires a top-level window belonging to this process.
        let controls = unsafe { interop.GetForWindow(HWND(window))? };
        let mut smtc = Self {
            controls,
            button_token: None,
            position_token: None,
            timeline_state: Arc::default(),
            applied: None,
            last_timeline: Instant::now(),
        };
        let buttons = events.clone();
        smtc.button_token =
            Some(smtc.controls.ButtonPressed(&TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let command = match args.Button()? {
                        Button::Play => Command::Play,
                        Button::Pause => Command::Pause,
                        Button::Next => Command::Next,
                        Button::Previous => Command::Previous,
                        Button::Stop => Command::Stop,
                        _ => return Ok(()),
                    };
                    buttons.send(command);
                }
                Ok(())
            }))?);
        let seeks = events.clone();
        let timeline_state = Arc::clone(&smtc.timeline_state);
        smtc.position_token = Some(smtc.controls.PlaybackPositionChangeRequested(
            &TypedEventHandler::<
                SystemMediaTransportControls,
                PlaybackPositionChangeRequestedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let ticks = args.RequestedPlaybackPosition()?.Duration;
                    if let Ok(position) = u64::try_from(ticks)
                        && let Some(state) = timeline_state.lock().unwrap().as_ref()
                        && let Some(track_id) = &state.track_id
                        && state.accepts_position(track_id, position / 10_000)
                    {
                        seeks.send(Command::SetPosition {
                            track_id: track_id.clone(),
                            position_ms: position / 10_000,
                        });
                    }
                }
                Ok(())
            }),
        )?);
        Ok(smtc)
    }

    pub fn sync(&mut self, current: Snapshot) -> Result<()> {
        let old = self.applied.as_ref();
        let metadata_changed = old.is_none_or(|old| current.metadata_changed(old));
        if metadata_changed {
            let updater = self.controls.DisplayUpdater()?;
            updater.ClearAll()?;
            if current.track_id.is_some() {
                updater.SetType(MediaPlaybackType::Music)?;
                let music = updater.MusicProperties()?;
                music.SetTitle(&HSTRING::from(&current.title))?;
                music.SetArtist(&HSTRING::from(&current.artist))?;
                music.SetAlbumTitle(&HSTRING::from(&current.album))?;
                if let Some(path) = &current.art_file {
                    if let Ok(async_op) =
                        StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_path()))
                        && let Ok(file) = async_op.join()
                        && let Ok(thumb) = RandomAccessStreamReference::CreateFromFile(&file)
                    {
                        let _ = updater.SetThumbnail(&thumb);
                    }
                }
            }
            updater.Update()?;
        }
        let status_changed = old.is_none_or(|old| current.status != old.status);
        if status_changed {
            self.controls.SetPlaybackStatus(match current.status {
                PlaybackStatus::Playing => MediaPlaybackStatus::Playing,
                PlaybackStatus::Paused => MediaPlaybackStatus::Paused,
                PlaybackStatus::Stopped => MediaPlaybackStatus::Stopped,
            })?;
        }
        if old.is_none_or(|old| {
            current.can_play != old.can_play || current.can_pause != old.can_pause
        }) {
            self.controls
                .SetIsEnabled(current.can_play || current.can_pause)?;
            self.controls.SetIsPlayEnabled(current.can_play)?;
            self.controls.SetIsPauseEnabled(current.can_pause)?;
            self.controls.SetIsStopEnabled(current.can_pause)?;
        }
        if old.is_none_or(|old| current.can_next != old.can_next) {
            self.controls.SetIsNextEnabled(current.can_next)?;
        }
        if old.is_none_or(|old| current.can_previous != old.can_previous) {
            self.controls.SetIsPreviousEnabled(current.can_previous)?;
        }
        let timeline_changed = metadata_changed
            || status_changed
            || old.is_none_or(|old| {
                current.can_seek != old.can_seek || current.seek_serial != old.seek_serial
            });
        let position_changed = self
            .timeline_state
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|old| old.position_ms != current.position_ms);
        if timeline_changed
            || (position_changed && self.last_timeline.elapsed() >= Duration::from_millis(500))
        {
            self.update_timeline(&current)?;
        }
        self.applied = Some(current);
        Ok(())
    }

    fn update_timeline(&mut self, state: &Snapshot) -> Result<()> {
        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
        let end_ms = state.duration_ms.unwrap_or_default();
        timeline.SetStartTime(time_span(0))?;
        timeline.SetEndTime(time_span(end_ms))?;
        timeline.SetMinSeekTime(time_span(0))?;
        timeline.SetMaxSeekTime(time_span(if state.can_seek { end_ms } else { 0 }))?;
        timeline.SetPosition(time_span(state.position_ms.min(end_ms)))?;
        self.controls.UpdateTimelineProperties(&timeline)?;
        *self.timeline_state.lock().unwrap() = Some(state.clone());
        self.last_timeline = Instant::now();
        Ok(())
    }
}

impl Drop for Smtc {
    fn drop(&mut self) {
        if let Some(token) = self.position_token {
            let _ = self.controls.RemovePlaybackPositionChangeRequested(token);
        }
        if let Some(token) = self.button_token {
            let _ = self.controls.RemoveButtonPressed(token);
        }
        let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Closed);
        let _ = self.controls.SetIsEnabled(false);
    }
}

fn time_span(ms: u64) -> TimeSpan {
    TimeSpan {
        Duration: ms.saturating_mul(10_000).min(i64::MAX as u64) as i64,
    }
}
