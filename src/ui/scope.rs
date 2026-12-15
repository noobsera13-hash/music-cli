//! Waveform visualizers drawn with Braille dots and CRT phosphor afterglow
//! (oscilloscope, stereo vectorscope, waveform ring — adapted from `sa1f3r/my-music-cli`, MIT)
//! plus retro animated Cassette mode.

use crate::core::art::Rgb;
use crate::core::fft::AnalysisFrame;
use crate::ui::art_widget::lerp_rgb;
use crate::ui::icons::fit_cells;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::f32::consts::PI;
use std::time::Instant;

const VISIBLE: f32 = 0.1;
const GRID: f32 = 0.22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Scope,
    Vector,
    Ring(bool),
}

#[derive(Default)]
pub struct DotGlow {
    key: Option<(Rect, Kind)>,
    w: usize,
    h: usize,
    level: Vec<f32>,
    last: Option<Instant>,
}

impl DotGlow {
    fn begin(&mut self, area: Rect, kind: Kind, persistence: f32) {
        let now = Instant::now();
        if self.key != Some((area, kind)) {
            self.key = Some((area, kind));
            self.w = usize::from(area.width) * 2;
            self.h = usize::from(area.height) * 4;
            self.level = vec![0.0; self.w * self.h];
        } else {
            let elapsed = self
                .last
                .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.5));
            let fade = (-elapsed / persistence).exp();
            for level in &mut self.level {
                *level *= fade;
            }
        }
        self.last = Some(now);
    }

    fn plot(&mut self, x: i32, y: i32, value: f32) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let level = &mut self.level[y as usize * self.w + x as usize];
        *level = level.max(value);
    }

    fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), value: f32) {
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as i32;
        for step in 0..=steps {
            let t = step as f32 / steps as f32;
            self.plot(
                (x0 + (x1 - x0) * t).round() as i32,
                (y0 + (y1 - y0) * t).round() as i32,
                value,
            );
        }
    }

    fn render(&self, buf: &mut Buffer, area: Rect, color: impl Fn(f32, f32) -> Rgb) {
        const BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
        for row in 0..usize::from(area.height) {
            for col in 0..usize::from(area.width) {
                let mut bits = 0u8;
                let mut bright = 0.0f32;
                for (dx, column) in BITS.iter().enumerate() {
                    for (dy, bit) in column.iter().enumerate() {
                        let level = self.level[(row * 4 + dy) * self.w + col * 2 + dx];
                        if level >= VISIBLE {
                            bits |= bit;
                            bright = bright.max(level);
                        }
                    }
                }
                if bits == 0 {
                    continue;
                }
                let base = color(
                    (col as f32 + 0.5) / f32::from(area.width),
                    (row as f32 + 0.5) / f32::from(area.height),
                );
                let rgb = phosphor(base, bright);
                let position = (area.x + col as u16, area.y + row as u16);
                if let Some(cell) = buf.cell_mut(position) {
                    cell.set_char(char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' '))
                        .set_fg(Color::Rgb(rgb.r, rgb.g, rgb.b));
                }
            }
        }
    }
}

fn phosphor(base: Rgb, level: f32) -> Rgb {
    let max = base.r.max(base.g).max(base.b).max(1);
    let lifted = if max < 170 {
        let k = 170.0 / f32::from(max);
        Rgb::new(
            (f32::from(base.r) * k).min(255.0) as u8,
            (f32::from(base.g) * k).min(255.0) as u8,
            (f32::from(base.b) * k).min(255.0) as u8,
        )
    } else {
        base
    };
    if level > 0.85 {
        lerp_rgb(
            lifted,
            Rgb::new(245, 248, 255),
            (level - 0.85) / 0.15 * 0.45,
        )
    } else {
        lerp_rgb(Rgb::new(16, 18, 24), lifted, (level / 0.85).powf(0.7))
    }
}

pub struct Palette {
    pub accent1: Rgb,
    pub accent2: Rgb,
}

impl Palette {
    fn across(&self, t: f32) -> Rgb {
        lerp_rgb(self.accent1, self.accent2, t)
    }
}

pub fn draw_scope(
    glow: &mut DotGlow,
    buf: &mut Buffer,
    area: Rect,
    analysis: &AnalysisFrame,
    palette: &Palette,
) {
    if area.width < 2 || area.height < 1 {
        return;
    }
    glow.begin(area, Kind::Scope, 0.09);
    let (w, h) = (glow.w as f32, glow.h as f32);
    let mid = (h - 1.0) * 0.5;
    let amp = (h - 1.0) * 0.5;
    for x in (0..glow.w as i32).step_by(6) {
        glow.plot(x, mid.round() as i32, GRID);
    }
    let points = &analysis.scope;
    let last = points.len() - 1;
    let at = |i: usize| (i as f32 * (w - 1.0) / last as f32, mid - points[i] * amp);
    for i in 0..last {
        glow.line(at(i), at(i + 1), 1.0);
    }
    glow.render(buf, area, |x, _| palette.across(x));
}

pub fn draw_vectorscope(
    glow: &mut DotGlow,
    buf: &mut Buffer,
    area: Rect,
    analysis: &AnalysisFrame,
    palette: &Palette,
) {
    if area.width < 2 || area.height < 1 {
        return;
    }
    glow.begin(area, Kind::Vector, 0.16);
    let (w, h) = (glow.w as f32, glow.h as f32);
    let (cx, cy) = ((w - 1.0) * 0.5, (h - 1.0) * 0.5);
    let ry = (h - 1.0) * 0.5;
    let rx = (ry * 2.0).min((w - 1.0) * 0.5);
    for step in (0..=(ry as i32 * 2)).step_by(4) {
        glow.plot(cx.round() as i32, step, GRID);
    }
    for step in (0..=(rx as i32 * 2)).step_by(6) {
        glow.plot((cx - rx).round() as i32 + step, cy.round() as i32, GRID);
    }
    let at = |(l, r): (f32, f32)| {
        let side = (r - l) * std::f32::consts::FRAC_1_SQRT_2;
        let mid = (l + r) * std::f32::consts::FRAC_1_SQRT_2;
        (cx + side * 0.75 * rx, cy - mid * 0.75 * ry)
    };
    for pair in analysis.xy.windows(2) {
        glow.line(at(pair[0]), at(pair[1]), 1.0);
    }
    glow.render(buf, area, |x, y| {
        let dx = (x - 0.5) * 2.0;
        let dy = (y - 0.5) * 2.0;
        palette.across(dx.hypot(dy).min(1.0))
    });
}

pub fn draw_ring(
    glow: &mut DotGlow,
    buf: &mut Buffer,
    area: Rect,
    cover: Rect,
    round: bool,
    analysis: &AnalysisFrame,
    palette: &Palette,
) {
    if area.width < 4 || area.height < 2 {
        return;
    }
    glow.begin(area, Kind::Ring(round), 0.11);
    let (w, h) = (glow.w as f32, glow.h as f32);
    let cx = f32::from(cover.x.saturating_sub(area.x)) * 2.0 + f32::from(cover.width);
    let cy = f32::from(cover.y.saturating_sub(area.y)) * 4.0 + f32::from(cover.height) * 2.0;
    let base_rx = (f32::from(cover.width) * 1.08).min(w * 0.45);
    let base_ry = (f32::from(cover.height) * 2.16).min(h * 0.45);
    let bass_push = 1.0 + analysis.bass * 0.14;
    let n = analysis.scope.len();
    let total = n * 2;
    let pt = |i: usize| -> (f32, f32) {
        let theta = (i as f32 / total as f32) * 2.0 * PI - PI * 0.5;
        let wave_idx = if i < n { i } else { total - 1 - i };
        let disp = 1.0 + analysis.scope[wave_idx] * 0.22;
        let (dx, dy) = if round {
            (theta.cos(), theta.sin())
        } else {
            let (c, s) = (theta.cos(), theta.sin());
            let m = c.abs().max(s.abs()).max(0.001);
            let sq_x = c / m;
            let sq_y = s / m;
            (c * 0.3 + sq_x * 0.7, s * 0.3 + sq_y * 0.7)
        };
        (
            cx + dx * base_rx * bass_push * disp,
            cy + dy * base_ry * bass_push * disp,
        )
    };
    for i in 0..total {
        glow.line(pt(i), pt((i + 1) % total), 1.0);
    }
    glow.render(buf, area, |x, y| {
        let angle = (y - 0.5).atan2(x - 0.5) / (2.0 * PI) + 0.5;
        palette.across(angle.clamp(0.0, 1.0))
    });
}

/// Retro animated cassette deck cover mode with spinning tape reels, cover-tinted shell,
/// track label strip, and bass level bar.
pub fn draw_cassette(
    buf: &mut Buffer,
    area: Rect,
    angle: f32,
    bass: f32,
    title: &str,
    artist: &str,
    accent1: Rgb,
    accent2: Rgb,
) {
    if area.width < 18 || area.height < 7 {
        return;
    }
    let w = area.width.min(44);
    let h = area.height.min(13).max(7);
    let x0 = area.x + (area.width - w) / 2;
    let y0 = area.y + (area.height - h) / 2;
    let shell_fg = Color::Rgb(accent1.r.max(90), accent1.g.max(90), accent1.b.max(90));
    let label_fg = Color::Rgb(245, 240, 224);
    let label_bg = Color::Rgb(
        (u16::from(accent1.r) / 4 + 28).min(255) as u8,
        (u16::from(accent1.g) / 4 + 26).min(255) as u8,
        (u16::from(accent1.b) / 4 + 32).min(255) as u8,
    );
    let accent2_fg = Color::Rgb(accent2.r.max(100), accent2.g.max(100), accent2.b.max(100));

    let put = |buf: &mut Buffer, x: u16, y: u16, ch: char, style: Style| {
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_char(ch).set_style(style);
        }
    };

    let border_style = Style::default().fg(shell_fg);
    // Outer cassette shell
    put(buf, x0, y0, '╭', border_style);
    put(buf, x0 + w - 1, y0, '╮', border_style);
    put(buf, x0, y0 + h - 1, '╰', border_style);
    put(buf, x0 + w - 1, y0 + h - 1, '╯', border_style);
    for x in (x0 + 1)..(x0 + w - 1) {
        put(buf, x, y0, '─', border_style);
        put(buf, x, y0 + h - 1, '─', border_style);
    }
    for y in (y0 + 1)..(y0 + h - 1) {
        put(buf, x0, y, '│', border_style);
        put(buf, x0 + w - 1, y, '│', border_style);
        for x in (x0 + 1)..(x0 + w - 1) {
            put(buf, x, y, ' ', Style::default().bg(Color::Rgb(18, 20, 26)));
        }
    }
    // Corner screws
    let screw = Style::default().fg(Color::Rgb(110, 118, 132));
    put(buf, x0 + 1, y0 + 1, '•', screw);
    put(buf, x0 + w - 2, y0 + 1, '•', screw);
    put(buf, x0 + 1, y0 + h - 2, '•', screw);
    put(buf, x0 + w - 2, y0 + h - 2, '•', screw);

    // Label strip at top inside shell
    let inner_w = w.saturating_sub(4);
    let label_y = y0 + 1;
    let label_style = Style::default()
        .fg(label_fg)
        .bg(label_bg)
        .add_modifier(Modifier::BOLD);
    let label_text = if title.is_empty() {
        "MUSIC-CLI HI-RES C-90".to_string()
    } else if artist.is_empty() {
        title.to_string()
    } else {
        format!("{artist} — {title}")
    };
    let fitted = fit_cells(&label_text, inner_w.saturating_sub(2));
    for x in (x0 + 2)..(x0 + w - 2) {
        put(buf, x, label_y, ' ', label_style);
    }
    buf.set_string(x0 + 3, label_y, fitted, label_style);

    // Tape window & spinning reels
    let win_y = y0 + h / 2;
    let phase = ((angle * 2.4).rem_euclid(4.0)) as usize;
    let spokes = ['┼', '✕', '┼', '✕'];
    let wheel = ['◐', '◓', '◑', '◒'];
    let left_x = x0 + w / 3;
    let right_x = x0 + (w * 2) / 3;
    let reel_style = Style::default().fg(accent2_fg).add_modifier(Modifier::BOLD);
    let tape_style = Style::default().fg(Color::Rgb(160, 140, 110));

    for x in (left_x + 2)..right_x.saturating_sub(1) {
        put(buf, x, win_y, '═', tape_style);
    }
    buf.set_string(
        left_x.saturating_sub(1),
        win_y,
        format!("({}{})", wheel[phase], spokes[phase]),
        reel_style,
    );
    buf.set_string(
        right_x.saturating_sub(1),
        win_y,
        format!("({}{})", wheel[(phase + 2) % 4], spokes[(phase + 1) % 4]),
        reel_style,
    );

    // Bottom trapezoid / VU bass meter
    let vu_y = y0 + h - 2;
    let meter_w = inner_w.saturating_sub(6) as usize;
    if meter_w >= 4 {
        let lit = ((bass.clamp(0.0, 1.0) * meter_w as f32).round() as usize).min(meter_w);
        let mx = x0 + (w - meter_w as u16) / 2;
        for i in 0..meter_w {
            let (ch, col) = if i < lit {
                ('▪', accent2_fg)
            } else {
                ('·', Color::Rgb(60, 68, 82))
            };
            put(buf, mx + i as u16, vu_y, ch, Style::default().fg(col));
        }
    }
}
