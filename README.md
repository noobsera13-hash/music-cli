# music-cli

Быстрый портативный Hi-Res аудиоплеер для терминала (Windows и Linux) на Rust (`ratatui` + `symphonia` + `cpal` / `wasapi` + `rustfft`).

## Установка одной командой

### Linux (x86_64)

```sh
curl -fsSL https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.sh | sh
```

### Arch Linux (x86_64, pacman) (починил многое https://github.com/Namilsk)

Скачай пакет `music-cli-0.2.1-1-x86_64.pkg.tar.zst` и установи его через `pacman`. [Пакет из релиза v0.2.1](https://github.com/noobsera13-hash/music-cli/releases/download/v0.2.1/music-cli-0.2.1-1-x86_64.pkg.tar.zst)

```sh
sudo pacman -U ./music-cli-0.2.1-1-x86_64.pkg.tar.zst
```

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.ps1 | iex
```

### Windows (CMD / Командная строка)

```cmd
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.ps1 | iex"
```

После установки открывай любой терминал и пиши:

```sh
music
```

- Если открыть терминал прямо внутри папки с музыкой и написать `music`, плеер сразу откроет треки из этой папки.
- Можно передать папку явно: `music ~/Music` (Linux) или `music "D:\Music"` (Windows).
- Подпапки внутри библиотеки автоматически работают как плейлисты.

### Сборка из исходников на Linux

Нужны `rust` (`cargo`), `pkg-config` и заголовочные файлы ALSA:
- Debian / Ubuntu: `sudo apt install libasound2-dev pkg-config`
- Fedora: `sudo dnf install alsa-lib-devel pkgconf-pkg-config`
- Arch: `sudo pacman -S alsa-lib pkgconf`

```sh
cargo build --release --locked
cp target/release/term-player ~/.local/bin/music
```

### Зависимости (обе опциональные)

- **`yt-dlp`** — для вкладки YouTube Music. Плеер умеет скачать его сам (`I`), либо возьмите с [github.com/yt-dlp/yt-dlp](https://github.com/yt-dlp/yt-dlp/releases); главное, чтобы бинарник был в `PATH` или рядом с плеером.
- **`ffmpeg`** — только для обложек при скачивании (`--embed-thumbnail`) и для приведения DASH-контейнера к обычному m4a. Без него скачивание работает, но файл будет без картинки.

Тексты песен берутся в таком порядке: `.lrc` рядом с аудиофайлом → встроенные теги (`USLT` / `LYRICS` / `©lyr`) → кэш → [lrclib.net](https://lrclib.net). Hotkeys работают и на русской раскладке — переключать язык не нужно.

## Возможности

- **Hi-Res локальный звук из коробки (один бинарник):** FLAC, WAV, ALAC, MP3, OGG, Opus, AAC/M4A, sinc-ресемплинг (`rubato`), на Linux вывод через ALSA / PipeWire / PulseAudio (F32/F64/I32/I16/U16), на Windows — WASAPI Shared + событийный **WASAPI Exclusive** с выбором ЦАП (`O`).
- **Обложки и визуализация:** 6-регионный shape-aware `ascii` (чистые цветные символы без закраски фона) и `hd` (`▀`), режимы `диск` / `3d ось` / `статика` (`V`), анимация сборки частицами, FFT-визуализатор (`eq` / `орбита` / `выкл`, клавиша `E`).
- **Режим Zen (`Tab` / `F`):** 3 раскладки по `L` (`обложка+текст`, `башни`, `обложка|текст`) с синхронизированными караоке-субтитрами и подсветкой активного слова (`.lrc`, встроенные теги, автопоиск `lrclib.net` + кэш).
- **Стриминг:**
  - **YouTube Music (`2`):** быстрый поиск строго по песням, стрим с перемоткой (HTTP Range + LRU), скачивание трека (`D`), автоустановка `yt-dlp` одной кнопкой (`I`), поддержка `cookies.txt` (`~/.config/term-player/cookies.txt` на Linux / `%LOCALAPPDATA%\term-player\cookies.txt` на Windows).
  - **Интернет-радио (`3`):** 21 кураторская станция (включая Radio Paradise FLAC, SomaFM, Nightride FM, Radio Record) + поиск по `radio-browser.info`, ICY-метаданные, избранное (`B`).

## Основные клавиши

| Клавиша | Действие |
|---|---|
| `Space` | Пауза / Пуск |
| `←` / `→` | Перемотка −10с / +10с |
| `N` / `P` | Следующий / Предыдущий трек |
| `Tab` / `F` | Режим Zen (обложка + субтитры / башни) |
| `L` | Сменить раскладку Zen |
| `V` / `G` / `E` | Режим обложки / `ascii`↔`hd` / визуализатор |
| `1` / `2` / `3` | Локальные / YouTube Music / Радио |
| `/` | Поиск · `S` / `Shift+S` — сортировка · `Z` / `R` — `⇄` / `↻` |
| `O` | Настройки (смена папки `C`, выбор ЦАП, WASAPI Shared/Exclusive `M`) |
| `?` / `Q` | Справка / Выход |
