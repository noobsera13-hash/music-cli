use crate::app::App;
use crate::app::ym::YmAuthDialog;
use crate::core::types::format_time_ms;
use crate::core::ym::model::YmSection;
use crate::ui::hitboxes::HitAction;
use crate::ui::icons::{cells, fit_cells};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};

pub fn draw_ym_list(frame: &mut Frame, app: &mut App, mut area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    // Section bar: F1 Моя волна | F2 Лайки | F3 Плейлисты | F4 Поиск
    let tabs_area = Rect::new(area.x, area.y, area.width, 1);
    area.y = area.y.saturating_add(1);
    area.height = area.height.saturating_sub(1);

    let mut x = tabs_area.x;
    for section in YmSection::ALL {
        let label = format!("F{} {}", section.index() + 1, section.label());
        let width = cells(&label);
        if x.saturating_add(width) > tabs_area.x.saturating_add(tabs_area.width) {
            break;
        }
        let rect = Rect::new(x, tabs_area.y, width, 1);
        let style = if app.ym.section == section {
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(Color::Rgb(150, 161, 181))
        };
        frame.render_widget(Paragraph::new(label).style(style), rect);
        app.hitboxes.add(rect, HitAction::YmSection(section));
        x = x.saturating_add(width).saturating_add(2);
    }

    // Account status bar + playlist breadcrumb
    if area.height > 0 {
        let info_area = Rect::new(area.x, area.y, area.width, 1);
        area.y = area.y.saturating_add(1);
        area.height = area.height.saturating_sub(1);

        let line = if let Some((_, title, _)) = &app.ym.open_playlist {
            if app.ym.section == YmSection::Playlists {
                Line::from(vec![
                    Span::styled("← Esc ", Style::default().fg(Color::Cyan)),
                    Span::styled(
                        format!("Плейлист: {title}"),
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

    if app.ym.is_busy() {
        frame.render_widget(
            Paragraph::new("Загрузка из Яндекс Музыки…")
                .style(Style::default().fg(Color::Rgb(150, 161, 181))),
            area,
        );
        return;
    }

    if let Some(error) = &app.ym.error {
        frame.render_widget(
            Paragraph::new(error.as_str())
                .style(Style::default().fg(Color::LightRed))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    app.hitboxes.add(area, HitAction::TrackList);

    if app.ym.section == YmSection::Playlists && app.ym.open_playlist.is_none() {
        if app.ym.playlists.is_empty() {
            let msg = if app.ym.account.is_none() {
                "Нажми L, чтобы войти в Яндекс Музыку и увидеть плейлисты."
            } else {
                "Плейлистов пока нет. Нажми F5, чтобы обновить."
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
            .ym
            .playlists
            .iter()
            .enumerate()
            .map(|(idx, pl)| {
                let is_sel = idx == app.ym.selected;
                let count = format!("{} тр.", pl.track_count);
                let title_w = area
                    .width
                    .saturating_sub(cells(&count).saturating_add(5))
                    .max(8);
                let title = fit_cells(&pl.title, title_w);
                let style = if is_sel {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(if is_sel { "▸ " } else { "  " }, style),
                    Span::styled(title, style),
                    Span::styled(
                        format!("  {count}"),
                        Style::default().fg(Color::Rgb(130, 142, 162)),
                    ),
                ]))
            })
            .collect();
        let mut state = ListState::default()
            .with_selected(Some(app.ym.selected))
            .with_offset(app.ym.scroll);
        frame.render_stateful_widget(List::new(items), area, &mut state);
        app.ym.scroll = state.offset();
        return;
    }

    let Some(tracks) = app.ym.current_tracks() else {
        return;
    };
    if tracks.is_empty() {
        let msg = match app.ym.section {
            YmSection::Search => "Введи запрос через / и нажми Enter для поиска в Яндекс Музыке.",
            YmSection::Wave if app.ym.account.is_none() => {
                "Нажми L, чтобы войти в Яндекс Музыку и запустить «Мою волну»."
            }
            YmSection::Likes if app.ym.account.is_none() => {
                "Нажми L, чтобы войти в Яндекс Музыку и открыть лайки."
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
            let is_sel = idx == app.ym.selected;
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
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else if !track.available {
                Style::default().fg(Color::Rgb(90, 96, 110))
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
        .with_selected(Some(app.ym.selected))
        .with_offset(app.ym.scroll);
    frame.render_stateful_widget(List::new(items), area, &mut state);
    app.ym.scroll = state.offset();
}

fn account_status_line(app: &App) -> Line<'static> {
    if let Some(account) = &app.ym.account {
        let plus = if account.has_plus {
            " · Плюс"
        } else {
            " · без Плюса"
        };
        Line::from(vec![
            Span::styled("Аккаунт: ", Style::default().fg(Color::Rgb(120, 130, 148))),
            Span::styled(
                format!("{}{plus}", account.display_name),
                Style::default().fg(Color::Green),
            ),
            Span::styled(
                if app.ym.section == YmSection::Likes {
                    if app.ym.show_all_likes {
                        " · F6: только музыка · B: лайк/снять"
                    } else {
                        " · F6: все типы · B: лайк/снять"
                    }
                } else {
                    " · L: аккаунт · B: лайк/снять · F9: в плейлист"
                },
                Style::default().fg(Color::Rgb(120, 130, 148)),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(
                "Не выполнен вход ",
                Style::default().fg(Color::Rgb(180, 140, 90)),
            ),
            Span::styled(
                "· L: войти · после входа F1: Моя волна · /: поиск",
                Style::default().fg(Color::Rgb(120, 130, 148)),
            ),
        ])
    }
}

pub fn draw_ym_auth_dialog(frame: &mut Frame, app: &App, area: Rect) {
    let Some(dialog) = &app.ym.auth_dialog else {
        return;
    };
    let width = area.width.saturating_sub(6).clamp(38, 66);
    let height = 13u16.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let popup = Rect::new(x, y, width, height);

    frame.render_widget(Clear, popup);
    let block = Block::default()
        .title(" Яндекс Музыка — аккаунт ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(2)])
        .split(inner);

    match dialog {
        YmAuthDialog::DeviceCode { code, status, .. } => {
            let mut lines = Vec::new();
            if let Some(code) = code {
                lines.push(Line::from(vec![
                    Span::styled(
                        "1. Нажми Enter или открой в браузере ",
                        Style::default().fg(Color::Rgb(150, 161, 181)),
                    ),
                    Span::styled(
                        code.verification_url.clone(),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::UNDERLINED),
                    ),
                ]));
                lines.push(Line::from(vec![
                    Span::styled(
                        "2. Введи в браузере код ",
                        Style::default().fg(Color::Rgb(150, 161, 181)),
                    ),
                    Span::styled(
                        code.user_code.clone(),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]));
                lines.push(Line::from(
                    "3. Подтверди вход в браузере. Здесь дождись статуса, затем нажми F1.",
                ));
            }
            lines.push(Line::from(Span::styled(
                status.clone(),
                Style::default().fg(Color::White),
            )));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), chunks[0]);
            frame.render_widget(
                Paragraph::new("Enter: открыть браузер · Tab: вставить токен · Esc: отмена")
                    .style(Style::default().fg(Color::Rgb(130, 142, 162)))
                    .wrap(Wrap { trim: true }),
                chunks[1],
            );
        }
        YmAuthDialog::TokenInput { input, status } => {
            let masked = "*".repeat(input.as_str().chars().count().min(40));
            let lines = vec![
                Line::from(Span::styled(
                    "OAuth-токен (скрыт при вводе):",
                    Style::default().fg(Color::Rgb(150, 161, 181)),
                )),
                Line::from(vec![
                    Span::styled("> ", Style::default().fg(Color::Yellow)),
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
                Paragraph::new("Enter: войти · Tab: вход по коду · Esc: отмена")
                    .style(Style::default().fg(Color::Rgb(130, 142, 162)))
                    .wrap(Wrap { trim: true }),
                chunks[1],
            );
        }
        YmAuthDialog::AccountMenu => {
            let lines = if let Some(acc) = &app.ym.account {
                vec![
                    Line::from(vec![
                        Span::styled(
                            "Пользователь: ",
                            Style::default().fg(Color::Rgb(150, 161, 181)),
                        ),
                        Span::styled(
                            acc.display_name.clone(),
                            Style::default()
                                .fg(Color::Green)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]),
                    Line::from(vec![
                        Span::styled(
                            "Яндекс Плюс: ",
                            Style::default().fg(Color::Rgb(150, 161, 181)),
                        ),
                        Span::styled(
                            if acc.has_plus {
                                "активен"
                            } else {
                                "нет (превью 30 сек)"
                            },
                            Style::default().fg(if acc.has_plus {
                                Color::Green
                            } else {
                                Color::Yellow
                            }),
                        ),
                    ]),
                    Line::from(""),
                    Line::from(Span::styled(
                        "Нажми Enter, чтобы выйти из аккаунта и удалить токен.",
                        Style::default().fg(Color::White),
                    )),
                ]
            } else {
                vec![Line::from("Вы не вошли в аккаунт.")]
            };
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), chunks[0]);
            frame.render_widget(
                Paragraph::new("Enter: выйти из аккаунта · Esc: закрыть")
                    .style(Style::default().fg(Color::Rgb(130, 142, 162))),
                chunks[1],
            );
        }
    }
}
