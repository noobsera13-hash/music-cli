use crate::app::App;
use crate::core::spotify::{SpKind, SpSection, SpStatus};
use crate::core::types::format_time_ms;
use crate::ui::hitboxes::HitAction;
use crate::ui::icons::{cells, fit_cells};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

const SP_GREEN: Color = Color::Rgb(30, 215, 96);

pub fn draw_spotify_list(frame: &mut Frame, app: &mut App, mut area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let tabs_area = Rect::new(area.x, area.y, area.width, 1);
    area.y = area.y.saturating_add(1);
    area.height = area.height.saturating_sub(1);

    let sections = [
        (SpSection::Liked, "F1 Любимые"),
        (SpSection::Playlists, "F2 Плейлисты"),
        (SpSection::Albums, "F3 Альбомы"),
        (SpSection::Search, "/ Поиск"),
    ];
    let mut x = tabs_area.x;
    for (section, label) in sections {
        let width = cells(label);
        if x.saturating_add(width) > tabs_area.right() {
            break;
        }
        let rect = Rect::new(x, tabs_area.y, width, 1);
        let style = if app.spotify.section == section {
            Style::default()
                .fg(SP_GREEN)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(Color::Rgb(150, 161, 181))
        };
        frame.render_widget(Paragraph::new(label).style(style), rect);
        app.hitboxes.add(rect, HitAction::SpSection(section));
        x = x.saturating_add(width).saturating_add(2);
    }

    if area.height > 0 {
        let info_area = Rect::new(area.x, area.y, area.width, 1);
        area.y = area.y.saturating_add(1);
        area.height = area.height.saturating_sub(1);
        let status_line = match &app.spotify.status {
            SpStatus::Ready { user } => {
                if !app.spotify.stack.is_empty() {
                    Line::from(vec![
                        Span::styled("← Esc ", Style::default().fg(Color::Cyan)),
                        Span::styled(
                            app.spotify.page.title.as_str(),
                            Style::default()
                                .fg(Color::White)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ])
                } else {
                    Line::from(vec![
                        Span::styled("● Spotify Premium: ", Style::default().fg(SP_GREEN)),
                        Span::styled(user.as_str(), Style::default().fg(Color::White)),
                        Span::styled(
                            "  [L выход · F5 обновить · F9 в плейлист]",
                            Style::default().fg(Color::Rgb(130, 142, 162)),
                        ),
                    ])
                }
            }
            SpStatus::WaitingBrowser => Line::from(Span::styled(
                "Ожидание подтверждения входа Spotify в браузере (127.0.0.1:8898)…",
                Style::default().fg(Color::Yellow),
            )),
            SpStatus::Connecting => Line::from(Span::styled(
                "Подключение к Spotify…",
                Style::default().fg(Color::Rgb(150, 161, 181)),
            )),
            SpStatus::Unavailable(msg) => Line::from(Span::styled(
                msg.as_str(),
                Style::default().fg(Color::LightRed),
            )),
            SpStatus::Unknown | SpStatus::LoggedOut => Line::from(vec![
                Span::styled("○ Не выполнен вход  ", Style::default().fg(Color::Yellow)),
                Span::styled(
                    "[L — войти через браузер · F7 — публичный импорт без входа]",
                    Style::default().fg(Color::Rgb(150, 161, 181)),
                ),
            ]),
        };
        frame.render_widget(Paragraph::new(status_line), info_area);
    }

    if area.height == 0 {
        return;
    }

    if app.spotify.busy {
        frame.render_widget(
            Paragraph::new("Загрузка из Spotify…")
                .style(Style::default().fg(Color::Rgb(150, 161, 181))),
            area,
        );
        return;
    }

    if let Some(err) = &app.spotify.error {
        frame.render_widget(
            Paragraph::new(err.as_str())
                .style(Style::default().fg(Color::LightRed))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    if !app.spotify.is_ready() {
        frame.render_widget(
            Paragraph::new(
                "Spotify Premium (Ogg Vorbis 320 kbps через librespot).\n\n\
                 Нажми L или Enter, чтобы войти через браузер (OAuth PKCE).\n\
                 Токен хранится зашифрованно в системном хранилище.\n\
                 Для публичного импорта плейлистов Spotify без входа используй F7.",
            )
            .style(Style::default().fg(Color::Rgb(140, 152, 172)))
            .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    app.hitboxes.add(area, HitAction::TrackList);

    let total = app.spotify.visible_len();
    if total == 0 {
        frame.render_widget(
            Paragraph::new(
                "Список пуст. Нажми F1 (Любимые), F2 (Плейлисты), F3 (Альбомы) или / (Поиск).",
            )
            .style(Style::default().fg(Color::Rgb(120, 130, 148)))
            .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    let mut items = Vec::with_capacity(total);
    for (idx, col) in app.spotify.page.collections.iter().enumerate() {
        let is_sel = idx == app.spotify.selected;
        let kind = match col.kind {
            SpKind::Playlist => "Плейлист",
            SpKind::Album => "Альбом",
        };
        let suffix = format!("{kind} · {} · {} тр.", col.by, col.total);
        let name_w = area
            .width
            .saturating_sub(cells(&suffix).saturating_add(6))
            .max(10);
        let name = fit_cells(&col.name, name_w).to_owned();
        let style = if is_sel {
            Style::default().fg(SP_GREEN).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        };
        items.push(ListItem::new(Line::from(vec![
            Span::styled(if is_sel { "▸ " } else { "  " }, style),
            Span::styled(name, style),
            Span::styled(
                format!("  {suffix}"),
                Style::default().fg(Color::Rgb(130, 142, 162)),
            ),
        ])));
    }

    let col_count = app.spotify.page.collections.len();
    for (i, track) in app.spotify.page.tracks.iter().enumerate() {
        let idx = col_count + i;
        let is_sel = idx == app.spotify.selected;
        let is_playing = app.snapshot.track_id == Some(track.track_id());
        let dur = if track.duration_ms > 0 {
            format_time_ms(track.duration_ms)
        } else {
            "--:--".into()
        };
        let label = format!("{} — {}", track.artist, track.title);
        let title_w = area
            .width
            .saturating_sub(cells(&dur).saturating_add(5))
            .max(10);
        let fitted = fit_cells(&label, title_w).to_owned();
        let style = if is_playing {
            Style::default().fg(SP_GREEN).add_modifier(Modifier::BOLD)
        } else if is_sel {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        };
        items.push(ListItem::new(Line::from(vec![
            Span::styled(
                if is_playing {
                    "▶ "
                } else if is_sel {
                    "▸ "
                } else {
                    "  "
                },
                style,
            ),
            Span::styled(fitted, style),
            Span::styled(
                format!("  {dur}"),
                Style::default().fg(Color::Rgb(130, 142, 162)),
            ),
        ])));
    }

    let mut state = ListState::default()
        .with_selected(Some(app.spotify.selected))
        .with_offset(app.spotify.scroll);
    frame.render_stateful_widget(List::new(items), area, &mut state);
    app.spotify.scroll = state.offset();
}
