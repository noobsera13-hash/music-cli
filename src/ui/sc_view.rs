use crate::app::App;
use crate::app::sc::ScAuthDialog;
use crate::core::sc::model::ScSection;
use crate::core::types::format_time_ms;
use crate::ui::hitboxes::HitAction;
use crate::ui::icons::{cells, fit_cells};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};

pub fn draw_sc_list(frame: &mut Frame, app: &mut App, mut area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let tabs_area = Rect::new(area.x, area.y, area.width, 1);
    area.y = area.y.saturating_add(1);
    area.height = area.height.saturating_sub(1);

    let mut x = tabs_area.x;
    for section in ScSection::ALL {
        let label = format!("F{} {}", section.index() + 1, section.label());
        let width = cells(&label);
        if x.saturating_add(width) > tabs_area.x.saturating_add(tabs_area.width) {
            break;
        }
        let rect = Rect::new(x, tabs_area.y, width, 1);
        let style = if app.sc.section == section {
            Style::default()
                .fg(Color::Rgb(255, 130, 50))
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(Color::Rgb(150, 161, 181))
        };
        frame.render_widget(Paragraph::new(label).style(style), rect);
        app.hitboxes.add(rect, HitAction::ScSection(section));
        x = x.saturating_add(width).saturating_add(2);
    }

    if area.height > 0 {
        let info_area = Rect::new(area.x, area.y, area.width, 1);
        area.y = area.y.saturating_add(1);
        area.height = area.height.saturating_sub(1);

        let line = if app.sc.section == ScSection::Discover {
            Line::from(if app.sc.discover_next.is_some() {
                "F6: ещё · F5: обновить · F9: в плейлист"
            } else {
                "F5: обновить ленту · F9: в плейлист"
            })
        } else if let Some((_, title, _)) = &app.sc.open_playlist {
            if app.sc.section == ScSection::Playlists {
                Line::from(vec![
                    Span::styled("← Esc ", Style::default().fg(Color::Cyan)),
                    Span::styled(
                        format!("Коллекция: {title}"),
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ),
                ])
            } else {
                account_status_line(app)
            }
        } else {
            account_status_line(app)
        };
        frame.render_widget(Paragraph::new(line), info_area);
    }

    if area.height == 0 {
        return;
    }

    if app.sc.is_busy() {
        frame.render_widget(
            Paragraph::new("Загрузка из SoundCloud…")
                .style(Style::default().fg(Color::Rgb(150, 161, 181))),
            area,
        );
        return;
    }

    if let Some(error) = &app.sc.error {
        frame.render_widget(
            Paragraph::new(error.as_str())
                .style(Style::default().fg(Color::LightRed))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    app.hitboxes.add(area, HitAction::TrackList);

    if app.sc.section == ScSection::Playlists && app.sc.open_playlist.is_none() {
        if app.sc.playlists.is_empty() {
            let msg = if app.sc.account.is_none() {
                "Введи запрос через / для поиска коллекций SoundCloud или нажми L для входа."
            } else {
                "Коллекций пока нет. Нажми F5 для обновления или / для поиска."
            };
            frame.render_widget(
                Paragraph::new(msg)
                    .style(Style::default().fg(Color::Rgb(120, 130, 148)))
                    .wrap(Wrap { trim: true }),
                area,
            );
            return;
        }
        let items: Vec<ListItem> = app
            .sc
            .playlists
            .iter()
            .enumerate()
            .map(|(idx, pl)| {
                let is_sel = idx == app.sc.selected;
                let suffix = format!("{} · {} тр.", pl.author, pl.track_count);
                let title_w = area
                    .width
                    .saturating_sub(cells(&suffix).saturating_add(5))
                    .max(8);
                let title = fit_cells(&pl.title, title_w).to_owned();
                let style = if is_sel {
                    Style::default()
                        .fg(Color::Rgb(255, 130, 50))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(if is_sel { "▸ " } else { "  " }, style),
                    Span::styled(title, style),
                    Span::styled(
                        format!("  {suffix}"),
                        Style::default().fg(Color::Rgb(130, 142, 162)),
                    ),
                ]))
            })
            .collect();
        let mut state = ListState::default()
            .with_selected(Some(app.sc.selected))
            .with_offset(app.sc.scroll);
        frame.render_stateful_widget(List::new(items), area, &mut state);
        app.sc.scroll = state.offset();
        return;
    }

    let Some(tracks) = app.sc.current_tracks() else {
        return;
    };
    if tracks.is_empty() {
        let msg = match app.sc.section {
            ScSection::Search => {
                "Введи запрос или ссылку soundcloud.com через / и нажми Enter (работает без входа)."
            }
            ScSection::Likes if app.sc.account.is_none() => {
                "Нажми L, чтобы войти в SoundCloud и открыть лайки."
            }
            _ => "Список пуст. Нажми F5, чтобы обновить.",
        };
        frame.render_widget(
            Paragraph::new(msg)
                .style(Style::default().fg(Color::Rgb(120, 130, 148)))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    let playing_id = app.queue.current().map(|entry| entry.track_id);
    let items: Vec<ListItem> = tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let is_sel = idx == app.sc.selected;
            let is_playing = playing_id == Some(track.track_id());
            let dur = track
                .duration_ms
                .map(format_time_ms)
                .unwrap_or_else(|| "--:--".into());
            let prefix = if is_playing {
                "▶ "
            } else if is_sel {
                "▸ "
            } else {
                "  "
            };
            let label = format!("{} — {}", track.artist, track.title);
            let avail_w = area
                .width
                .saturating_sub(cells(&dur).saturating_add(4))
                .max(8);
            let text = fit_cells(&label, avail_w).to_owned();
            let style = if is_playing {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else if is_sel {
                Style::default()
                    .fg(Color::Rgb(255, 130, 50))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            ListItem::new(Line::from(vec![
                Span::styled(prefix, style),
                Span::styled(text, style),
                Span::styled(
                    format!(" {dur}"),
                    Style::default().fg(Color::Rgb(120, 130, 148)),
                ),
            ]))
        })
        .collect();

    let mut state = ListState::default()
        .with_selected(Some(app.sc.selected))
        .with_offset(app.sc.scroll);
    frame.render_stateful_widget(List::new(items), area, &mut state);
    app.sc.scroll = state.offset();
}

fn account_status_line(app: &App) -> Line<'static> {
    if let Some(user) = &app.sc.account {
        Line::from(vec![
            Span::styled("Аккаунт: ", Style::default().fg(Color::Rgb(120, 130, 148))),
            Span::styled(user.username.clone(), Style::default().fg(Color::Green)),
            Span::styled(
                "  · L: аккаунт · F5: обновить",
                Style::default().fg(Color::Rgb(120, 130, 148)),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(
                "Гостевой режим ",
                Style::default().fg(Color::Rgb(255, 160, 90)),
            ),
            Span::styled(
                "· / поиск и ссылки без входа · L: вход по токену (лайки и коллекции)",
                Style::default().fg(Color::Rgb(120, 130, 148)),
            ),
        ])
    }
}

pub fn draw_sc_auth_dialog(frame: &mut Frame, app: &App, area: Rect) {
    let Some(dialog) = &app.sc.auth_dialog else {
        return;
    };
    let width = area.width.saturating_sub(6).clamp(38, 66);
    let height = 11u16.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let popup = Rect::new(x, y, width, height);

    frame.render_widget(Clear, popup);
    let block = Block::default()
        .title(" SoundCloud — аккаунт ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Rgb(255, 130, 50)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(2)])
        .split(inner);

    match dialog {
        ScAuthDialog::TokenInput { input, status } => {
            let masked = "*".repeat(input.as_str().chars().count().min(40));
            let lines = vec![
                Line::from(Span::styled(
                    "Cookies oauth_token и oauth_refresh_token через пробел (скрыто):",
                    Style::default().fg(Color::Rgb(150, 161, 181)),
                )),
                Line::from(vec![
                    Span::styled("> ", Style::default().fg(Color::Rgb(255, 130, 50))),
                    Span::styled(masked, Style::default().fg(Color::White)),
                    Span::styled("▌", Style::default().fg(Color::Cyan)),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    status.clone(),
                    Style::default().fg(Color::White),
                )),
            ];
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), chunks[0]);
            frame.render_widget(
                Paragraph::new("Enter: войти · Esc: отмена")
                    .style(Style::default().fg(Color::Rgb(130, 142, 162))),
                chunks[1],
            );
        }
        ScAuthDialog::AccountMenu => {
            let lines = if let Some(user) = &app.sc.account {
                vec![
                    Line::from(vec![
                        Span::styled(
                            "Пользователь: ",
                            Style::default().fg(Color::Rgb(150, 161, 181)),
                        ),
                        Span::styled(
                            user.username.clone(),
                            Style::default()
                                .fg(Color::Green)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]),
                    Line::from(""),
                    Line::from("Нажми Shift+X, чтобы выйти из аккаунта SoundCloud и удалить токен."),
                ]
            } else {
                vec![Line::from("Вы не вошли в аккаунт.")]
            };
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), chunks[0]);
            frame.render_widget(
                Paragraph::new("Shift+X: выйти · Enter/Esc: закрыть")
                    .style(Style::default().fg(Color::Rgb(130, 142, 162))),
                chunks[1],
            );
        }
    }
}
