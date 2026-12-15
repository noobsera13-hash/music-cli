use crate::app::App;
use crate::app::playlists::{EntryFilter, Screen};
use crate::core::diagnostics::redact;
use crate::core::library::imported::{Counts, ImportedEntry, ImportedPlaylist, Resolution};
use crate::ui::hitboxes::{HitAction, HitLayer, HitboxRegistry};
use crate::ui::keymap::command_key;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use std::io::{self, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Import,
    Submit,
    Back,
    Playlist(usize),
    Entry(usize),
    Filter(EntryFilter),
    CopyMissed,
    Download,
    DownloadFolder,
    SubmitDownloadFolder,
    SaveRemote,
    PlaySelected,
    PlayAll,
}

pub fn activate(app: &mut App, action: Action) {
    match action {
        Action::Toggle => app.toggle_playlists(),
        Action::Import => app.begin_playlist_import(),
        Action::Submit => app.submit_playlist_import(),
        Action::Back => app.cancel_or_back_playlists(),
        Action::Playlist(index) => {
            app.playlists.selection = index;
            app.open_selected_playlist();
        }
        Action::Entry(index) => {
            app.playlists.entry = index;
            app.playlists.message = None;
        }
        Action::Filter(filter) => app.playlists.set_filter(filter),
        Action::CopyMissed => {
            if let Some(Screen::Details(index)) = app.playlists.screen {
                let playlist = &app.playlists.store.playlists[index];
                app.playlists.message = Some(match copy_missed(playlist, io::stdout().lock()) {
                    Ok(0) => "В плейлисте нет пропусков".into(),
                    Ok(count) => {
                        format!("Список передан терминалу для копирования (OSC 52) · {count} тр.")
                    }
                    Err(_) => "Не удалось передать список терминалу для копирования".into(),
                });
            }
        }
        Action::Download => app.choose_playlist_download_folder(false),
        Action::DownloadFolder => app.choose_playlist_download_folder(true),
        Action::SaveRemote => app.save_remote_track(),
        Action::SubmitDownloadFolder => app.submit_playlist_download_folder(),
        Action::PlaySelected => {
            if let Some(Screen::Details(index)) = app.playlists.screen
                && let Some(entry) = app.playlists.selected_entry()
            {
                app.play_imported_playlist(index, Some(entry));
            }
        }
        Action::PlayAll => {
            if let Some(Screen::Details(index)) = app.playlists.screen {
                app.play_imported_playlist(index, None);
            }
        }
    }
    app.hitboxes.invalidate();
}

pub fn handle_key(app: &mut App, key: KeyEvent) {
    let code = command_key(key);
    match (app.playlists.screen, code) {
        (_, Some(KeyCode::F(7))) => activate(app, Action::Toggle),
        (_, Some(KeyCode::Esc)) => activate(app, Action::Back),
        (Some(Screen::SaveRemote), Some(KeyCode::Enter)) => activate(app, Action::SaveRemote),
        (Some(Screen::DownloadFolder(_)), Some(KeyCode::Enter)) => {
            activate(app, Action::SubmitDownloadFolder)
        }
        (Some(Screen::Input), Some(KeyCode::Enter)) => activate(app, Action::Submit),
        (Some(Screen::Input | Screen::DownloadFolder(_) | Screen::SaveRemote), _) => {
            if app.playlists.input.handle_key(key) {
                app.playlists.message = None;
            }
        }
        (Some(Screen::Browse), Some(KeyCode::Char('i' | 'I'))) => activate(app, Action::Import),
        (Some(Screen::Browse), Some(KeyCode::Enter)) => app.open_selected_playlist(),
        (Some(Screen::Details(_)), Some(KeyCode::Enter)) => activate(app, Action::PlaySelected),
        (Some(Screen::Details(_)), Some(KeyCode::Tab)) => {
            let next = app.playlists.filter.next(app.playlists.counts.remote > 0);
            activate(app, Action::Filter(next));
        }
        (Some(Screen::Details(_)), Some(KeyCode::Char('a' | 'A'))) => {
            activate(app, Action::Filter(EntryFilter::All))
        }
        (Some(Screen::Details(_)), Some(KeyCode::Char('l' | 'L'))) => {
            activate(app, Action::Filter(EntryFilter::Local))
        }
        (Some(Screen::Details(_)), Some(KeyCode::Char('y' | 'Y'))) => {
            activate(app, Action::Filter(EntryFilter::YouTube))
        }
        (Some(Screen::Details(_)), Some(KeyCode::Char('r' | 'R')))
            if app.playlists.counts.remote > 0 =>
        {
            activate(app, Action::Filter(EntryFilter::Remote))
        }
        (Some(Screen::Details(_)), Some(KeyCode::Char('s' | 'S'))) => {
            activate(app, Action::Filter(EntryFilter::Missed))
        }
        (Some(Screen::Details(_)), Some(KeyCode::Char('c' | 'C'))) => {
            activate(app, Action::CopyMissed)
        }
        (Some(Screen::Details(_)), Some(KeyCode::Char('d' | 'D'))) => activate(
            app,
            if key
                .modifiers
                .contains(crossterm::event::KeyModifiers::SHIFT)
            {
                Action::DownloadFolder
            } else {
                Action::Download
            },
        ),
        (Some(Screen::Details(_)), Some(KeyCode::F(5))) => activate(app, Action::PlayAll),
        (_, Some(KeyCode::Up | KeyCode::Char('k' | 'K'))) => app.playlists.move_selection(-1),
        (_, Some(KeyCode::Down | KeyCode::Char('j' | 'J'))) => app.playlists.move_selection(1),
        (_, Some(KeyCode::PageUp)) => app.playlists.move_selection(-10),
        (_, Some(KeyCode::PageDown)) => app.playlists.move_selection(10),
        (_, Some(KeyCode::Home)) => app.playlists.move_selection(isize::MIN),
        (_, Some(KeyCode::End)) => app.playlists.move_selection(isize::MAX),
        _ => {}
    }
    app.hitboxes.invalidate();
}

fn summary(total: usize, counts: Counts) -> String {
    format!(
        "Всего {total}  ·  Локально {}  ·  YouTube Music {}  ·  Стриминги {}  ·  Пропуски {}",
        counts.local, counts.youtube, counts.remote, counts.missed
    )
}

fn original_label(entry: &ImportedEntry) -> String {
    let title = if entry.original.title.is_empty() {
        "Без названия"
    } else {
        &entry.original.title
    };
    let label = if entry.original.artist.is_empty() {
        title.into()
    } else {
        format!("{} · {title}", entry.original.artist)
    };
    redact(&label)
}

fn copy_missed(playlist: &ImportedPlaylist, mut output: impl Write) -> io::Result<usize> {
    let mut missed = playlist
        .entries
        .iter()
        .filter(|entry| matches!(entry.resolution, Resolution::Missed(_)))
        .peekable();
    if missed.peek().is_none() {
        return Ok(0);
    }

    // OSC 52 writes to the host clipboard when enabled by the terminal.
    output.write_all(b"\x1b]52;c;")?;
    let mut encoded =
        base64::write::EncoderWriter::new(&mut output, &base64::engine::general_purpose::STANDARD);
    let mut count = 0;
    for entry in missed {
        if count > 0 {
            encoded.write_all(b"\n")?;
        }
        encoded.write_all(original_label(entry).as_bytes())?;
        count += 1;
    }
    let output = encoded.finish()?;
    output.write_all(b"\x07")?;
    output.flush()?;
    Ok(count)
}

fn resolution(entry: &ImportedEntry) -> (&str, Color, String) {
    match &entry.resolution {
        Resolution::Local(path) => (
            "Локально",
            Color::Green,
            redact(&crate::core::library::index::path_label(path)),
        ),
        Resolution::YouTube(item) => (
            "YouTube",
            Color::Cyan,
            redact(&format!("{} · {}", item.artist, item.title)),
        ),
        Resolution::Yandex(item) => ("Яндекс", Color::Yellow, redact(&item.title)),
        Resolution::SoundCloud(item) => ("SoundCloud", Color::LightRed, redact(&item.title)),
        Resolution::Spotify(item) => ("Spotify", Color::Green, redact(&item.title)),
        Resolution::Vk(item) => ("VK", Color::LightBlue, redact(&item.title)),
        Resolution::Missed(reason) => ("Пропуск", Color::Yellow, redact(reason)),
    }
}

fn message(frame: &mut Frame, area: Rect, text: &str, color: Color) {
    frame.render_widget(
        Paragraph::new(text)
            .style(Style::new().fg(color))
            .wrap(Wrap { trim: true }),
        area,
    );
}

fn rows(selected: usize, len: usize, viewport: Rect) -> impl Iterator<Item = (usize, Rect, Style)> {
    let capacity = usize::from(viewport.height);
    let offset = selected
        .saturating_sub(capacity / 2)
        .min(len.saturating_sub(capacity));
    (offset..len)
        .take(capacity)
        .enumerate()
        .map(move |(row, index)| {
            let area = Rect::new(viewport.x, viewport.y + row as u16, viewport.width, 1);
            let style = if index == selected {
                Style::new()
                    .bg(Color::Rgb(28, 38, 53))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            (index, area, style)
        })
}

fn add_button(
    frame: &mut Frame,
    hitboxes: &mut HitboxRegistry,
    area: Rect,
    cursor: &mut Position,
    label: &str,
    action: Action,
) {
    if area.is_empty() {
        return;
    }
    let width = super::icons::cells(label);
    if cursor.x > 0 && cursor.x.saturating_add(width) > area.width {
        cursor.y += 1;
        cursor.x = 0;
    }
    if cursor.y >= area.height {
        return;
    }
    let position = Rect::new(
        area.x + cursor.x,
        area.y + cursor.y,
        width.min(area.width),
        1,
    );
    frame.render_widget(
        Paragraph::new(label).style(Style::new().fg(Color::Cyan)),
        position,
    );
    hitboxes.register(
        position,
        area,
        HitAction::Playlists(action),
        HitLayer::Modal,
    );
    cursor.x = cursor.x.saturating_add(width + 2);
}

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    let state = &app.playlists;
    let Some(screen) = state.screen else { return };
    let popup = match screen {
        Screen::Input | Screen::DownloadFolder(_) | Screen::SaveRemote | Screen::Progress => {
            super::centered_rect(86, 54, area)
        }
        _ => super::centered_rect(90, 84, area),
    };
    frame.render_widget(Clear, popup);
    let title = match screen {
        Screen::Browse => " Плейлисты ",
        Screen::Input => " Импорт плейлиста ",
        Screen::DownloadFolder(_) => " Папка загрузок ",
        Screen::SaveRemote => " Добавить трек в плейлист ",
        Screen::Progress => " Импорт плейлиста ",
        Screen::Details(_) => " Результаты импорта ",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(Style::new().fg(Color::Rgb(83, 106, 127)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let footer_rows = match (screen, inner.width) {
        (Screen::Details(_), ..30) => 3,
        (Screen::Details(_), ..80) => 2,
        _ => 1,
    };
    let [body, footer] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(footer_rows)]).areas(inner);
    let dim = Color::Rgb(159, 173, 194);
    let hitboxes = &mut app.hitboxes;
    let mut button = Position::default();
    match screen {
        Screen::Browse => {
            let playlists = &state.store.playlists;
            if playlists.is_empty() {
                message(
                    frame,
                    body,
                    state.message.as_deref().unwrap_or(
                        "Здесь появятся импортированные плейлисты. Для первого импорта нажми I.",
                    ),
                    dim,
                );
            }
            for (index, area, style) in rows(state.selection, playlists.len(), body) {
                let item = &playlists[index];
                let text = format!("{}  ·  {} тр.", redact(&item.name), item.entries.len());
                frame.render_widget(Paragraph::new(text).style(style), area);
                hitboxes.register(
                    area,
                    body,
                    HitAction::Playlists(Action::Playlist(index)),
                    HitLayer::Modal,
                );
            }
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                "I Импорт",
                Action::Import,
            );
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                "Esc Закрыть",
                Action::Back,
            );
        }
        Screen::Input | Screen::DownloadFolder(_) | Screen::SaveRemote => {
            let [hint, input, status] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Length(2),
                Constraint::Min(0),
            ])
            .areas(body);
            message(
                frame,
                hint,
                if matches!(screen, Screen::DownloadFolder(_)) {
                    "Куда сохранить треки YouTube Music? Shift+D меняет папку."
                } else if screen == Screen::SaveRemote {
                    "Введи название существующего или нового плейлиста."
                } else {
                    "Ссылка Spotify, Deezer, Apple Music или путь к M3U, M3U8, CSV, TXT, JSON."
                },
                dim,
            );
            let (before, after) = state.input.visible_parts(input.width.saturating_sub(2));
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::raw("> "),
                    Span::raw(before),
                    Span::styled("▌", Style::new().fg(Color::Cyan)),
                    Span::raw(after),
                ])),
                input,
            );
            if let Some(text) = &state.message {
                message(frame, status, text, Color::Yellow);
            }
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                if matches!(screen, Screen::DownloadFolder(_)) {
                    "Enter Скачать"
                } else if screen == Screen::SaveRemote {
                    "Enter Сохранить"
                } else {
                    "Enter Импорт"
                },
                if matches!(screen, Screen::DownloadFolder(_)) {
                    Action::SubmitDownloadFolder
                } else if screen == Screen::SaveRemote {
                    Action::SaveRemote
                } else {
                    Action::Submit
                },
            );
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                "Esc Назад",
                Action::Back,
            );
        }
        Screen::Progress => {
            let [name, status] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(body);
            if let Some(job) = &state.job {
                let progress = job.progress.lock().unwrap().clone();
                let text = if state.cancelling {
                    "Отмена импорта…".into()
                } else if progress.total == 0 {
                    "Читаю список треков…".into()
                } else {
                    format!(
                        "{}  ·  {}/{}",
                        redact(&progress.name),
                        progress.counts.total(),
                        progress.total
                    )
                };
                message(frame, name, &text, Color::White);
                if progress.total > 0 {
                    message(
                        frame,
                        status,
                        &summary(progress.total, progress.counts),
                        dim,
                    );
                }
            }
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                "Esc Отменить",
                Action::Back,
            );
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                "F7 Свернуть",
                Action::Toggle,
            );
        }
        Screen::Details(index) => {
            let playlist = &state.store.playlists[index];
            let [name, counts, note, list, selected] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(2),
                Constraint::Length(if playlist.note.is_some() { 3 } else { 0 }),
                Constraint::Min(1),
                Constraint::Length(3),
            ])
            .areas(body);
            frame.render_widget(
                Paragraph::new(redact(&playlist.name))
                    .style(Style::new().add_modifier(Modifier::BOLD)),
                name,
            );
            let totals = state.counts;
            let mut offset = Position::default();
            for (filter, name, count) in [
                (EntryFilter::All, "A Все", playlist.entries.len()),
                (EntryFilter::Local, "L Локально", totals.local),
                (EntryFilter::YouTube, "Y YouTube", totals.youtube),
                (EntryFilter::Remote, "R Стриминги", totals.remote),
                (EntryFilter::Missed, "S Пропуски", totals.missed),
            ] {
                if filter == EntryFilter::Remote && count == 0 {
                    continue;
                }
                let name = if counts.width < 48 { &name[..1] } else { name };
                let label = if state.filter == filter {
                    format!("[{name} {count}]")
                } else {
                    format!("{name} {count}")
                };
                add_button(
                    frame,
                    hitboxes,
                    counts,
                    &mut offset,
                    &label,
                    Action::Filter(filter),
                );
            }
            if let Some(text) = &playlist.note {
                message(frame, note, text, Color::Yellow);
            }
            if state.visible_entries.is_empty() {
                message(frame, list, "Нет треков с таким статусом", dim);
            }
            for (index, area, style) in rows(state.entry, state.visible_entries.len(), list) {
                let entry = &playlist.entries[state.visible_entries[index]];
                let (label, color, _) = resolution(entry);
                let line = Line::from(vec![
                    Span::styled(format!("{label:<8} "), Style::new().fg(color)),
                    Span::raw(original_label(entry)),
                ]);
                frame.render_widget(Paragraph::new(line).style(style), area);
                hitboxes.register(
                    area,
                    list,
                    HitAction::Playlists(Action::Entry(index)),
                    HitLayer::Modal,
                );
            }
            if let Some(batch) = &state.batch {
                let label = batch.progress.label();
                let text = if batch.cancelling() {
                    format!("Отмена… · {label}")
                } else {
                    label
                };
                message(frame, selected, &text, Color::Cyan);
            } else if let Some(text) = &state.message {
                message(frame, selected, text, dim);
            } else if let Some(index) = state.selected_entry() {
                let entry = &playlist.entries[index];
                let (label, color, detail) = resolution(entry);
                let album = if entry.original.album.is_empty() {
                    String::new()
                } else {
                    format!("  ·  Альбом {}", redact(&entry.original.album))
                };
                let text = format!(
                    "{}/{}  ·  {label} · {detail}{album}",
                    state.entry + 1,
                    state.visible_entries.len()
                );
                message(frame, selected, &text, color);
            }
            let compact = footer.width < 54;
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                if compact {
                    "F5 Все"
                } else {
                    "F5 Играть все"
                },
                Action::PlayAll,
            );
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                if state.batch.is_some() {
                    "D Отменить"
                } else {
                    "D Скачать"
                },
                Action::Download,
            );
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                if compact {
                    "C Пропуски"
                } else {
                    "C Копировать пропуски"
                },
                Action::CopyMissed,
            );
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                "Esc Назад",
                Action::Back,
            );
            add_button(
                frame,
                hitboxes,
                footer,
                &mut button,
                if compact {
                    "Enter Играть"
                } else {
                    "Enter Играть отсюда"
                },
                Action::PlaySelected,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use crossterm::event::KeyModifiers;
    use serde_json::json;

    fn playlist() -> ImportedPlaylist {
        serde_json::from_value(json!({
            "name": "Импорт",
            "entries": [
                {"original": {"artist": "Кино", "title": "Первый"}, "resolution": {"Missed": "нет"}},
                {"original": {"title": "На диске"}, "resolution": {"Local": "track.flac"}},
                {"original": {"title": "Последний"}, "resolution": {"Missed": "нет"}}
            ]
        })).unwrap()
    }

    #[test]
    fn filtered_selection_maps_to_original_indices_and_handles_empty_views() {
        let (mut app, _, _) = App::for_test(AppConfig::default());
        app.playlists.store.playlists.push(playlist());
        app.open_selected_playlist();
        let press = |app: &mut App, code| handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut app, KeyCode::Char('ы')); // S on the Russian layout
        assert_eq!(app.playlists.visible_entries, [0, 2]);
        press(&mut app, KeyCode::End);
        assert_eq!(app.playlists.selected_entry(), Some(2));
        press(&mut app, KeyCode::Char('y'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.playlists.selected_entry(), None);
        assert!(app.playlists.message.is_none());
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.playlists.visible_entries, [1]);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.playlists.filter, EntryFilter::YouTube);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.playlists.filter, EntryFilter::Missed);
        app.open_selected_playlist();
        assert_eq!(app.playlists.visible_entries, [0, 1, 2]);
    }

    #[test]
    fn remote_filter_keeps_original_rows_and_all_buttons_fit_on_small_terminals() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _, _) = App::for_test(AppConfig::default());
        let mut mixed = playlist();
        for resolution in [
            json!({"Yandex": {"id": 1, "title": "a", "artist": "", "album": "", "available": true}}),
            json!({"SoundCloud": {"id": "2", "title": "b", "artist": ""}}),
            json!({"Spotify": {"uri": "spotify:track:3", "title": "c", "artist": "", "album": "", "duration_ms": 3000}}),
            json!({"Vk": {"owner_id": 1, "audio_id": 4, "title": "d", "artist": ""}}),
        ] {
            mixed.entries.push(ImportedEntry {
                original: Default::default(),
                resolution: serde_json::from_value(resolution).unwrap(),
            });
        }
        app.playlists.store.playlists.push(mixed);
        app.open_selected_playlist();
        let press = |app: &mut App, code| handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut app, KeyCode::Char('y'));
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.playlists.filter, EntryFilter::Remote);
        assert_eq!(app.playlists.visible_entries, [3, 4, 5, 6]);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.playlists.filter, EntryFilter::Missed);
        press(&mut app, KeyCode::Char('к')); // R on the Russian layout
        assert_eq!(app.playlists.selected_entry(), Some(3));
        press(&mut app, KeyCode::End);
        assert_eq!(app.playlists.selected_entry(), Some(6));

        for width in [32, 36, 40, 56, 64, 80, 92, 126] {
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    app.hitboxes.begin_frame(area, true);
                    draw(frame, &mut app, area);
                })
                .unwrap();
            for action in [
                Action::Filter(EntryFilter::Remote),
                Action::Filter(EntryFilter::Missed),
                Action::PlayAll,
                Action::Download,
                Action::CopyMissed,
                Action::Back,
                Action::PlaySelected,
            ] {
                let action = HitAction::Playlists(action);
                let target = app
                    .hitboxes
                    .target(&action)
                    .unwrap_or_else(|| panic!("missing {action:?} at {width}"));
                let pos = Position::new(target.rect.x, target.rect.y);
                assert_eq!(app.hitboxes.hit(pos, true), Some(target));
            }
        }
    }

    #[test]
    fn clipboard_request_contains_only_missed_titles_in_playlist_order() {
        let mut playlist = playlist();
        let mut output = Vec::new();
        assert_eq!(copy_missed(&playlist, &mut output).unwrap(), 2);
        let content = output
            .strip_prefix(b"\x1b]52;c;")
            .unwrap()
            .strip_suffix(b"\x07")
            .unwrap();
        assert_eq!(
            STANDARD.decode(content).unwrap(),
            "Кино · Первый\nПоследний".as_bytes()
        );
        playlist
            .entries
            .retain(|entry| matches!(entry.resolution, Resolution::Local(_)));
        output.clear();
        assert_eq!(copy_missed(&playlist, &mut output).unwrap(), 0);
        assert!(output.is_empty());
    }
}
