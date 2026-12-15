use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use std::io::{self, IsTerminal};

pub fn auto_compatibility() -> bool {
    compatibility_reason().is_some()
}

pub fn compatibility_reason() -> Option<&'static str> {
    if std::env::var_os("NO_COLOR").is_some() {
        return Some("задана переменная NO_COLOR");
    }
    let term = std::env::var("TERM").unwrap_or_default();
    if matches!(
        term.as_str(),
        "linux" | "dumb" | "vt100" | "vt220" | "cons25"
    ) {
        return Some("базовый терминал (TERM)");
    }
    let modern_windows = [
        "WT_SESSION",
        "TERM_PROGRAM",
        "ConEmuANSI",
        "MSYSTEM",
        "ALACRITTY_WINDOW_ID",
        "ALACRITTY_SOCKET",
        "ALACRITTY_LOG",
        "WEZTERM_EXECUTABLE",
        "KITTY_WINDOW_ID",
        "COLORTERM",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some());
    if cfg!(windows) && io::stdout().is_terminal() && !modern_windows && !term.starts_with("xterm")
    {
        return Some("старый Windows conhost/cmd (запусти через Windows Terminal)");
    }
    None
}

pub fn detected_terminal() -> String {
    if std::env::var_os("WT_SESSION").is_some() {
        return "Windows Terminal".into();
    }
    if std::env::var_os("KITTY_WINDOW_ID").is_some() {
        return "Kitty".into();
    }
    if std::env::var_os("WEZTERM_EXECUTABLE").is_some() {
        return "WezTerm".into();
    }
    if std::env::var_os("ALACRITTY_WINDOW_ID").is_some()
        || std::env::var_os("ALACRITTY_SOCKET").is_some()
        || std::env::var_os("ALACRITTY_LOG").is_some()
    {
        return "Alacritty".into();
    }
    if std::env::var_os("KONSOLE_VERSION").is_some() {
        return "Konsole".into();
    }
    if let Ok(prog) = std::env::var("TERM_PROGRAM")
        && !prog.trim().is_empty()
    {
        return prog;
    }
    if let Ok(term) = std::env::var("TERM")
        && !term.trim().is_empty()
    {
        return term;
    }
    if cfg!(windows) {
        "Windows Console (conhost)".into()
    } else {
        "Неизвестный терминал".into()
    }
}

pub fn apply_compatibility(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        let fallback = match cell.symbol() {
            "─" | "–" | "−" | "—" | "▔" => "-",
            "━" => "=",
            "│" => "|",
            "┌" | "┐" | "└" | "┘" => "+",
            "▁" | "▂" | "▏" | "▎" => ".",
            "▃" | "▄" | "▀" | "▍" | "▌" | "▐" => ":",
            "▅" | "▆" | "▇" | "▋" | "▊" | "▉" => "*",
            "█" | "▓" | "■" | "▤" => "#",
            "⣿" | "◆" | "★" | "✦" => "*",
            "·" | "…" | "▪" => ".",
            "▶" | "→" | "▸" | "›" | "↗" | "»" => ">",
            "◀" | "←" | "‹" | "«" => "<",
            "↑" => "^",
            "↓" => "v",
            "✓" | "±" => "+",
            "×" => "x",
            "●" | "○" => "o",
            "♪" | "♫" | "•" => "*",
            "Ⅱ" => "|",
            "≡" => "=",
            _ => "",
        };
        if !fallback.is_empty() {
            cell.set_symbol(fallback);
        }
        cell.fg = Color::Reset;
        if cell.bg != Color::Reset && cell.symbol() != " " {
            cell.modifier.insert(Modifier::REVERSED);
        }
        cell.bg = Color::Reset;
        cell.modifier.remove(Modifier::DIM);
    }
}

#[derive(Default)]
pub struct ConsoleEncoding {
    #[cfg(windows)]
    previous: Option<u32>,
}

impl ConsoleEncoding {
    pub fn utf8() -> Self {
        #[cfg(windows)]
        if io::stdout().is_terminal() {
            use windows_sys::Win32::System::Console::{GetConsoleOutputCP, SetConsoleOutputCP};
            const UTF8: u32 = 65001;
            // Change the attached output console only. Rust already writes UTF-8 to pipes.
            let previous = unsafe { GetConsoleOutputCP() };
            if previous != 0 && previous != UTF8 && unsafe { SetConsoleOutputCP(UTF8) } != 0 {
                return Self {
                    previous: Some(previous),
                };
            }
        }
        Self::default()
    }
}

impl Drop for ConsoleEncoding {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(previous) = self.previous {
            use windows_sys::Win32::System::Console::{GetConsoleOutputCP, SetConsoleOutputCP};
            unsafe {
                if GetConsoleOutputCP() == 65001 {
                    SetConsoleOutputCP(previous);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn compatibility_replaces_ui_symbols_and_keeps_wide_graphemes() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 12, 1));
        buffer.set_string(0, 0, "┌─●█ 日本👩‍🎤", Color::Cyan);
        apply_compatibility(&mut buffer);
        assert_eq!(buffer[(0, 0)].symbol(), "+");
        assert_eq!(buffer[(1, 0)].symbol(), "-");
        assert_eq!(buffer[(2, 0)].symbol(), "o");
        assert_eq!(buffer[(3, 0)].symbol(), "#");
        assert_eq!(buffer[(5, 0)].symbol(), "日");
        assert_eq!(buffer[(7, 0)].symbol(), "本");
        assert_eq!(buffer[(9, 0)].symbol(), "👩‍🎤");
        assert!(buffer.content.iter().all(|cell| cell.fg == Color::Reset));
    }
}
