use crate::app::App;
use crate::app::vk::VkAuthDialog;
use crate::core::types::format_time_ms;
use crate::core::vk::api::OAUTH_SIGN_IN_URL;
use crate::core::vk::model::VkSection;
use crate::ui::hitboxes::HitAction;
use crate::ui::icons::{cells, fit_cells};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};

const VK_BLUE: Color = Color::Rgb(74, 158, 255);

pub fn draw_vk_list(frame: &mut Frame, app: &mut App, mut area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let tabs_area = Rect::new(area.x, area.y, area.width, 1);
    area.y = area.y.saturating_add(1);
    area.height = area.height.saturating_sub(1);

    let sections = [
        (VkSection::MyAudio, "F1 Моя музыка"),
        (VkSection::Playlists, "F2 Плейлисты"),
        (VkSection::Recommendations, "F3 Рекомендации"),
        (VkSection::Search, "/ Поиск"),
    ];
    let mut x = tabs_area.x;
    for (section, label) in sections {
        let width = cells(label);
        if x.saturating_add(width) > tabs_area.right() {
            break;
        }
        let rect = Rect::new(x, tabs_area.y, width, 1);
        let style = if app.vk.section == section {
            Style::default()
                .fg(VK_BLUE)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(Color::Rgb(150, 161, 181))
        };
        frame.render_widget(Paragraph::new(label).style(style), rect);
        app.hitboxes.add(rect, HitAction::VkSection(section));
        x = x.saturating_add(width).saturating_add(2);
    }

    if area.height > 0 {
        let info_area = Rect::new(area.x, area.y, area.width, 1);
        area.y = area.y.saturating_add(1);
        area.height = area.height.saturating_sub(1);
        let line = if let Some((title, _)) = &app.vk.open_playlist
            && app.vk.section == VkSection::Playlists
        {
            Line::from(vec![
                Span::styled("← Esc ", Style::default().fg(Color::Cyan)),
                Span::styled(
                    format!("Плейлист VK: {title}"),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
            ])
        } else if let Some(user) = &app.vk.account {
            Line::from(vec![
                Span::styled("● VK: ", Style::default().fg(VK_BLUE)),
                Span::styled(
                    user.display_name.as_str(),
                    Style::default().fg(Color::White),
                ),
                Span::styled(
                    "  [L аккаунт · B в мою музыку · F5 обновить · F9 в плейлист]",
                    Style::default().fg(Color::Rgb(130, 142, 162)),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled("○ Не выполнен вход  ", Style::default().fg(Color::Yellow)),
                Span::styled(
                    "[Нажми L для входа по токену VK]",
                    Style::default().fg(Color::Rgb(150, 161, 181)),
                ),
            ])
        };
        frame.render_widget(Paragraph::new(line), info_area);
    }

    if area.height == 0 {
        return;
    }

    if app.vk.is_busy() {
        frame.render_widget(
            Paragraph::new("Загрузка из VK Музыки…")
                .style(Style::default().fg(Color::Rgb(150, 161, 181))),
            area,
        );
        return;
    }

    if let Some(err) = &app.vk.error {
        frame.render_widget(
            Paragraph::new(err.as_str())
                .style(Style::default().fg(Color::LightRed))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    if app.vk.account.is_none() {
        frame.render_widget(
            Paragraph::new(
                "VK Музыка — моя музыка, плейлисты, рекомендации и поиск.\n\n\
                 Нажми L или Enter, чтобы открыть страницу входа VK и вставить токен.\n\
                 Токен хранится зашифрованно (DPAPI на Windows / 0600 на Linux/macOS).",
            )
            .style(Style::default().fg(Color::Rgb(140, 152, 172)))
            .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    app.hitboxes.add(area, HitAction::TrackList);

    if app.vk.section == VkSection::Playlists && app.vk.open_playlist.is_none() {
        if app.vk.playlists.is_empty() {
            frame.render_widget(
                Paragraph::new("Плейлистов VK пока нет. Нажми F5 для обновления.")
                    .style(Style::default().fg(Color::Rgb(120, 130, 148)))
                    .wrap(Wrap { trim: true }),
                area,
            );
            return;
        }
        let items: Vec<ListItem> = app
            .vk
            .playlists
            .iter()
            .enumerate()
            .map(|(idx, pl)| {
                let is_sel = idx == app.vk.selected;
                let suffix = format!("{} тр.", pl.track_count);
                let title_w = area
                    .width
                    .saturating_sub(cells(&suffix).saturating_add(5))
                    .max(8);
                let title = fit_cells(&pl.title, title_w).to_owned();
                let style = if is_sel {
                    Style::default().fg(VK_BLUE).add_modifier(Modifier::BOLD)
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
            .with_selected(Some(app.vk.selected))
            .with_offset(app.vk.scroll);
        frame.render_stateful_widget(List::new(items), area, &mut state);
        app.vk.scroll = state.offset();
        return;
    }

    let Some(tracks) = app.vk.current_tracks() else {
        return;
    };
    if tracks.is_empty() {
        let msg = match app.vk.section {
            VkSection::Search => "Введи запрос через / и нажми Enter для поиска по VK Музыке.",
            _ => "Треков не найдено. Нажми F5 для обновления.",
        };
        frame.render_widget(
            Paragraph::new(msg)
                .style(Style::default().fg(Color::Rgb(120, 130, 148)))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    let items: Vec<ListItem> = tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let is_sel = idx == app.vk.selected;
            let is_playing = app.snapshot.track_id == Some(track.track_id());
            let dur = track
                .duration_ms
                .map(format_time_ms)
                .unwrap_or_else(|| "--:--".into());
            let suffix = if track.unavailable {
                format!("недоступен · {dur}")
            } else {
                dur
            };
            let label = format!("{} — {}", track.artist, track.title);
            let title_w = area
                .width
                .saturating_sub(cells(&suffix).saturating_add(5))
                .max(10);
            let fitted = fit_cells(&label, title_w).to_owned();
            let style = if track.unavailable {
                Style::default().fg(Color::DarkGray)
            } else if is_playing {
                Style::default().fg(VK_BLUE).add_modifier(Modifier::BOLD)
            } else if is_sel {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            ListItem::new(Line::from(vec![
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
                    format!("  {suffix}"),
                    Style::default().fg(Color::Rgb(130, 142, 162)),
                ),
            ]))
        })
        .collect();
    let mut state = ListState::default()
        .with_selected(Some(app.vk.selected))
        .with_offset(app.vk.scroll);
    frame.render_stateful_widget(List::new(items), area, &mut state);
    app.vk.scroll = state.offset();
}

pub fn draw_vk_auth_dialog(frame: &mut Frame, app: &App, area: Rect) {
    let Some(dialog) = &app.vk.auth_dialog else {
        return;
    };
    let width = area.width.min(72).max(36);
    let height = area.height.min(13).max(8);
    let rect = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .title(" Вход в VK Музыку ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(VK_BLUE));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    match dialog {
        VkAuthDialog::TokenInput { input, status } => {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Length(2),
                    Constraint::Length(3),
                    Constraint::Min(1),
                ])
                .split(inner);
            frame.render_widget(
                Paragraph::new(format!("1. Открой в браузере:\n{OAUTH_SIGN_IN_URL}"))
                    .style(Style::default().fg(Color::Cyan))
                    .wrap(Wrap { trim: true }),
                chunks[0],
            );
            frame.render_widget(
                Paragraph::new(status.as_str())
                    .style(Style::default().fg(Color::Gray))
                    .wrap(Wrap { trim: true }),
                chunks[1],
            );
            let masked = if input.as_str().is_empty() {
                "Вставь URL blank.html#access_token=... или токен и нажми Enter".to_string()
            } else {
                format!(
                    "{} ({} симв.)",
                    "•".repeat(input.as_str().chars().count().min(24)),
                    input.as_str().chars().count()
                )
            };
            frame.render_widget(
                Paragraph::new(masked)
                    .block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title(" Токен / URL "),
                    )
                    .style(Style::default().fg(Color::White)),
                chunks[2],
            );
            frame.render_widget(
                Paragraph::new("Enter — войти · Esc — закрыть")
                    .style(Style::default().fg(Color::DarkGray)),
                chunks[3],
            );
        }
        VkAuthDialog::AccountMenu => {
            let name = app
                .vk
                .account
                .as_ref()
                .map(|u| u.display_name.as_str())
                .unwrap_or("—");
            frame.render_widget(
                Paragraph::new(format!(
                    "Аккаунт VK: {name}\n\n[Enter / X] — выйти и удалить сохранённый токен\n[Esc] — закрыть"
                ))
                .style(Style::default().fg(Color::White))
                .wrap(Wrap { trim: true }),
                inner,
            );
        }
    }
}
