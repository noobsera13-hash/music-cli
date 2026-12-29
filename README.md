<p align="center">
  <img src="assets/banner.svg" alt="music-cli — Hi-Res Terminal Audio Player in Rust" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/noobsera13-hash/music-cli/releases/latest">
    <img src="https://img.shields.io/github/v/release/noobsera13-hash/music-cli?style=for-the-badge&logo=github&color=3FE0A8&labelColor=0D1117" alt="Latest Release" />
  </a>
  <a href="https://github.com/noobsera13-hash/music-cli/actions/workflows/build.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/noobsera13-hash/music-cli/build.yml?branch=main&style=for-the-badge&logo=githubactions&logoColor=white&label=CI&labelColor=0D1117" alt="CI Status" />
  </a>
  <a href="https://github.com/noobsera13-hash/music-cli/releases">
    <img src="https://img.shields.io/github/downloads/noobsera13-hash/music-cli/total?style=for-the-badge&logo=icloud&logoColor=5CE1E6&color=5CE1E6&labelColor=0D1117" alt="Downloads" />
  </a>
  <a href="https://github.com/noobsera13-hash/music-cli/stargazers">
    <img src="https://img.shields.io/github/stars/noobsera13-hash/music-cli?style=for-the-badge&logo=starship&logoColor=FFBD2E&color=FFBD2E&labelColor=0D1117" alt="Stars" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/noobsera13-hash/music-cli?style=for-the-badge&color=7B8CFF&labelColor=0D1117" alt="License MIT" />
  </a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-2024-DEA584?style=flat-square&logo=rust&logoColor=white&labelColor=121A24" alt="Rust" />
  <img src="https://img.shields.io/badge/Windows-x64%20%7C%20x86-0078D6?style=flat-square&logo=windows&logoColor=white&labelColor=121A24" alt="Windows" />
  <img src="https://img.shields.io/badge/Linux-x86__64%20%7C%20Arch-FCC624?style=flat-square&logo=linux&logoColor=black&labelColor=121A24" alt="Linux" />
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon%20%7C%20Intel-999999?style=flat-square&logo=apple&logoColor=white&labelColor=121A24" alt="macOS" />
  <img src="https://img.shields.io/badge/Android-8.0%2B%20APK-3DDC84?style=flat-square&logo=android&logoColor=white&labelColor=121A24" alt="Android" />
  <img src="https://img.shields.io/badge/Termux-CLI-000000?style=flat-square&logo=gnubash&logoColor=white&labelColor=121A24" alt="Termux" />
</p>

<p align="center">
  <b>Быстрый портативный Hi-Res аудиоплеер для терминала на Rust</b> (<code>ratatui</code>, <code>symphonia</code>, <code>cpal</code>, <code>rustfft</code>)<br/>
  Локальный lossless, YouTube Music, Яндекс Музыка, SoundCloud, Spotify Premium, VK Музыка, интернет-радио, караоке, 5-полосный EQ, кассета/осциллограф и нативное приложение для Android.
</p>

<p align="center">
  <a href="#официальные-сборки"><b>Скачать</b></a> ·
  <a href="#возможности"><b>Возможности</b></a> ·
  <a href="#установка"><b>Установка</b></a> ·
  <a href="#android"><b>Android</b></a> ·
  <a href="#основные-клавиши"><b>Клавиши</b></a> ·
  <a href="docs/APPEARANCE.md"><b>Настройка вида</b></a> ·
  <a href="docs/SECURITY.md"><b>Безопасность</b></a>
</p>

---

<p align="center">
  <img src="assets/demo.gif" alt="music-cli demo" width="820" />
  <br/>
  <sub><a href="docs/APPEARANCE.md">Как настроить шрифт, цвета и HD-обложки как на видео →</a></sub>
</p>

<p align="center">
  <img src="assets/platforms-card.svg" alt="Экосистема music-cli: 5 источников, ядро Rust, 5 платформ" width="100%" />
</p>

---

## Возможности

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🎧 Hi-Res звук из коробки</h3>
      Один бинарник без внешних кодеков: <b>FLAC, WAV, ALAC, MP3, OGG, Opus, AAC/M4A</b>, sinc-ресемплинг (<code>rubato</code>).<br/>
      • <b>Windows:</b> WASAPI Shared + событийный <b>WASAPI Exclusive</b> с выбором ЦАП (<code>O</code>)<br/>
      • <b>Linux:</b> ALSA / PipeWire / PulseAudio (F32/F64/I32/I16/U16)<br/>
      • <b>macOS:</b> нативный CoreAudio и автовосстановление при отключении ЦАП
    </td>
    <td width="50%" valign="top">
      <h3>🎨 Обложки, кассета, FFT и Zen-караоке</h3>
      • Режимы обложек: <code>ASCII</code>, <code>ascii+mini</code>, <code>mini</code>, <code>Pixel</code> (<code>▀</code>) и <code>HD</code> (Kitty / Sixel / iTerm2); размер ASCII для слоистых стилей — <code>z</code> (1x–5x)<br/>
      • Анимации: <code>диск</code>, <code>3d ось</code>, <code>статика</code>, <code>кассета</code> (<code>V</code>), сборка частицами<br/>
      • Визуализаторы (<code>E</code>): столбики, вокруг обложки, <b>осциллограф</b>, <b>векторскоп</b>, <b>кольцо</b><br/>
      • <b>Караоке</b> с подсветкой (<code>.lrc</code>, теги, <code>lrclib.net</code>, прикрепление <code>T</code>) и передача обложек в <b>Windows SMTC</b> и <b>Linux MPRIS</b>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🌐 7 источников музыки</h3>
      • <b>[1] Локальная библиотека:</b> все треки (<code>F1</code>), папки-плейлисты (<code>F4</code>), авто-отслеживание изменений<br/>
      • <b>[2] YouTube Music:</b> каталог, «Моя волна», cookies/OAuth, предзагрузка, скачивание с тегами (<code>D</code>/<code>Shift+D</code>)<br/>
      • <b>[3] Интернет-радио:</b> 21+ станция (Radio Paradise FLAC, SomaFM, Nightride FM) + <code>radio-browser.info</code><br/>
      • <b>[4] Яндекс Музыка:</b> поиск, «Моя волна» с автопополнением, фильтр лайков (музыка/подкасты), плейлисты (<code>L</code>, <code>B</code>)<br/>
      • <b>[5] SoundCloud:</b> поиск, лента Discover (<code>F4</code>/<code>F6</code>), лайки, плейлисты и управляемый кэш (<code>L</code>)<br/>
      • <b>[6] Spotify Premium:</b> Ogg Vorbis 320 kbps через <code>librespot</code>, любимые, плейлисты, альбомы, поиск (<code>L</code>)<br/>
      • <b>[7] VK Музыка:</b> моя музыка, плейлисты, рекомендации, поиск, добавление (<code>L</code>, <code>B</code>)
    </td>
    <td width="50%" valign="top">
      <h3>🎛️ DSP, импорт, фон и Discord</h3>
      • <b>5-полосный EQ</b>, <b>скорость</b> (<code>&lt;</code>/<code>&gt;</code>/<code>0</code>), <b>нормализация громкости</b> и <b>плавный переход</b> (авто-байпас в Exclusive)<br/>
      • <b>Фоновое управление:</b> Windows SMTC с обложкой + хоткеи + трей (<code>F8</code>), Linux MPRIS2 (<code>mpris:artUrl</code>)<br/>
      • <b>Импорт плейлистов (<code>F7</code>):</b> ссылки <b>Spotify, Deezer, Apple Music</b>, <code>.m3u/.m3u8</code>, <code>.csv</code>, <code>.txt</code>, <code>.json</code> + фильтры, копирование пропусков и пакетная загрузка (<code>D</code>)<br/>
      • <b>Единый прокси</b> (<code>HTTP_PROXY</code> / <code>O</code>), диагностика терминала с копированием и <b>Discord RPC</b>
    </td>
  </tr>
</table>

---

## Официальные сборки

> [!TIP]
> Все официальные бинарники собираются автоматически в GitHub Actions и публикуются с контрольными суммами `SHA256SUMS` на странице [GitHub Releases](https://github.com/noobsera13-hash/music-cli/releases/latest).

| Платформа | Способ установки | Файл в релизе |
|---|---|---|
| **Windows x64** | [PowerShell-установщик](#windows-powershell) | `music.exe` |
| **Windows x86 (32 бита)** | [Тот же установщик PowerShell](#windows-powershell) | `music-windows-x86.exe` |
| **Arch Linux / Manjaro / EndeavourOS** | [Готовый пакет `pacman -U`](#arch-linux-manjaro-и-endeavouros-x86_64) | `music-cli-<версия>-1-x86_64.pkg.tar.zst` |
| **Debian / Ubuntu (`.deb`)** | `sudo apt install ./music-cli_*_amd64.deb` | `music-cli_<версия>_amd64.deb` |
| **Fedora / другие Linux x64** | [Скрипт `install.sh`](#ubuntu-debian-fedora-и-другие-linux-x86_64) | `music-linux-x86_64` |
| **Linux ARM64 и др.** | [Сборка из исходников](#сборка-из-исходников) | Исходники |
| **macOS (Apple Silicon & Intel)** | [Скрипт `install.sh`](#macos-apple-silicon-и-intel) | `music-macos-arm64`, `music-macos-x86_64` |
| **Android 8.0+** | [Нативное приложение (Compose + Media3)](#android) | `music-cli-android.apk` |
| **Termux (Android CLI)** | [Сборка в Termux](docs/TERMUX.md) | `scripts/build-termux.sh` |

<p align="center">
  <a href="https://github.com/noobsera13-hash/music-cli/releases/latest">
    <img src="https://img.shields.io/badge/Скачать_последний_релиз-GitHub_Releases-3FE0A8?style=for-the-badge&logo=github&logoColor=0D1117&labelColor=102924" alt="Скачать последний релиз" />
  </a>
  <a href="docs/SECURITY.md">
    <img src="https://img.shields.io/badge/SHA--256_и_Безопасность-docs%2FSECURITY.md-5CE1E6?style=for-the-badge&logo=shield&logoColor=0D1117&labelColor=132232" alt="Безопасность и SHA-256" />
  </a>
</p>

---

## Установка

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.ps1 | iex
```

Установщик сам выбирает `music.exe` (x64) или `music-windows-x86.exe` (x86), проверяет `SHA256SUMS` и добавляет команду в `PATH`. Для запуска может понадобиться Visual C++ Redistributable той же разрядности.

<details>
<summary>Установка через CMD или с другим именем команды (<code>music-cli</code>)</summary>

**CMD (Командная строка):**
```cmd
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.ps1 | iex"
```

**Если команда `music` уже занята:**
```powershell
irm https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.ps1 -OutFile install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 -CommandName music-cli
```

</details>

### Ubuntu, Debian, Fedora и другие Linux (x86_64)

```sh
curl -fsSL https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.sh | sh
```

Скачивает готовый `music-linux-x86_64` и сверяет SHA-256 по `SHA256SUMS`. Нужны совместимая glibc и ALSA (`libasound2` / `libasound2t64` в Debian/Ubuntu, `alsa-lib` в Fedora). Для скачивания бинарника в текущую папку передай `sh -s -- --no-install`. Для другого имени команды передай `sh -s -- --name music-cli`.

### Arch Linux, Manjaro и EndeavourOS (x86_64)

Скачай готовый `music-cli-<версия>-1-x86_64.pkg.tar.zst` из [GitHub Releases](https://github.com/noobsera13-hash/music-cli/releases/latest) (собирается автоматически через `arch-package.yml`, без компиляции Rust на твоём ПК):

```sh
sudo pacman -U ./music-cli-*-x86_64.pkg.tar.zst
```

### macOS (Apple Silicon и Intel)

```sh
curl -fsSL https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.sh | sh
```

Установщик выбирает `music-macos-arm64` или `music-macos-x86_64` и проверяет `SHA256SUMS`. HD-обложки работают в Kitty, iTerm2 и терминалах с Sixel; помощник YouTube Music автоматически ставит универсальный `yt-dlp_macos` с проверкой SHA-256.

> [!NOTE]
> Для обновления закрой плеер и запусти тот же установщик. На Windows после первой установки открой новое окно терминала; на Linux/macOS убедись, что `$HOME/.local/bin` есть в `PATH`.

---

## Android

Для **Android 8.0+** доступно нативное приложение **v0.5.0** на **Kotlin + Jetpack Compose + AndroidX Media3 (ExoPlayer)** (`com.musiccli.android`) в фирменном терминальном стиле:

- **Источники:** локальная медиатека (FLAC/MP3/Opus/WebM), **YouTube Music** (с входом в аккаунт, гостевым режимом и понятной диагностикой ошибок), **Яндекс Музыка** (поиск, лайки, плейлисты, «Моя волна»), **VK Музыка** (моя музыка, плейлисты, рекомендации, поиск) и **интернет-радио**
- **Импорт плейлистов:** YouTube, Spotify, Яндекс, Deezer, Apple Music и CSV/текст
- **Плеер:** бейдж и карточка **«О файле»** (кодек, битрейт, частота, разрядность), синхронные тексты **LRCLIB / `.lrc`** + Zen-режим, визуализаторы и ретро-темы (**HD / ASCII / Pixel / Кассета / Спектр / Плазма**), таймер сна, выбор обложки, очередь и сохранение офлайн
- **Безопасность и фон:** шифрование токенов через **Android Keystore (AES-GCM)**, `allowBackup="false"`, Audio Focus / Ducking / Noisy и управление с экрана блокировки

Скачай `music-cli-android.apk` и `SHA256SUMS` из [GitHub Releases](https://github.com/noobsera13-hash/music-cli/releases/latest). Подробности о сборке и разрешениях — в [android/README.md](android/README.md).

---

## Запуск в терминале

```sh
music                # восстановить прошлую папку и вкладку
music ~/Music        # Linux / macOS — открыть конкретную папку
music "D:\Music"     # Windows — открыть конкретную папку
```

- `F1` — **все треки** библиотеки без дублей (приоритет у копии ближе к корню).
- `F4` — **плейлисты** по папкам; `F5` — играть всю папку с подпапками.
- `F7` — **импорт плейлистов** из `.m3u/.m3u8`, `.csv` (Exportify/Spotify), `.txt`, `.json` и публичных ссылок Spotify (`open.spotify.com/...`) с сопоставлением по локальной библиотеке и YouTube Music.

## Основные клавиши

| Клавиша | Действие |
|---|---|
| `Space` | Пауза / Пуск |
| `←` / `→` | Перемотка −10с / +10с |
| `N` / `P` | Следующий / Предыдущий трек |
| `Tab` / `F` | Вид плеера: Split → Обложка + караоке → Обложка \| текст → Чистая обложка · `Esc` назад |
| `V` / `G` / `E` | Режим обложки (`диск` / `3d ось` / `статика` / `кассета`) · `ASCII → ascii+mini → mini → Pixel → HD` · Визуализатор (`Столбики` / `Вокруг` / `Осциллограф` / `Векторскоп` / `Кольцо` / `Выкл`) |
| `<` / `>` / `0` | Скорость воспроизведения −0.1x / +0.1x / сброс 1.0x |
| `H` / `Р` | Показать или скрыть руки в Zen-режиме |
| `1`–`7` | Локальные / YouTube Music / Радио / Яндекс Музыка / SoundCloud / Spotify / VK Музыка |
| `F9` / `Shift+F9` | Сохранить потоковый трек в плейлист (без скачивания) / Добавить в очередь |
| `/` · `S` · `x/X` / `r/R` · `z/Z` | Поиск · Сортировка (`Shift+S` — обратная) · Перемешать (`⇄`) / Повтор (`↻`) · Размер ASCII: `1x/2x/3x/4x/5x` для `ascii+mini` и `mini` |
| `D` / `B` / `L` | Скачать трек с тегами (`Shift+D` обновить теги/обложку; на вкладке SoundCloud — скачать все лайки и коллекции в `SoundCloud/`) · Лайк (ЯМ/VK) / Избранное радио · Вход в аккаунт |
| `O` | Настройки: папка (`C`), ЦАП (`R` обновить), WASAPI (`M`), EQ, скорость/нормализация/кроссфейд, прокси, кэш, диагностика, Discord RPC |
| `F7` / `F8` / `T` | Импорт плейлистов · Трей Windows · Прикрепить локальный текст (`.lrc` / `.txt`) |
| `?` / `Q` | Справка / Выход |

---

## Автосохранение

- Каждый проигранный трек YouTube Music и SoundCloud сохраняется в открытую папку с музыкой (теги и обложка внутри файла). Отключить: `"auto_save_played": false` в `config.json`.
- `D` на вкладке SoundCloud скачивает все лайки в `SoundCloud/Likes/` и каждую коллекцию в `SoundCloud/Playlists/<название>/` (с `cover.jpg`). Уже скачанные треки пропускаются по метке `[sc-<id>]` в имени файла. Порядок как в SoundCloud сохраняется: номер трека в тегах (1 = самый новый лайк, сортировка `S` → «Альбом») и плейлист `Likes.m3u8` / `<название>.m3u8` в каждой папке.

## Подробности и тонкая настройка

### Вход в SoundCloud

Веб-вход SoundCloud теперь состоит из двух cookies: `oauth_token` (живёт 24 часа) и `oauth_refresh_token` (позволяет продлить вход). Форк хранит оба и сам обновляет токен, поэтому вход нужен один раз.

1. Открой приватное окно и войди в soundcloud.com.
2. Инструменты разработчика → Storage / Application → Cookies → `https://soundcloud.com`: скопируй `oauth_token` и `oauth_refresh_token`.
3. Закрой приватное окно **без выхода из аккаунта** (выход отзывает вход).
4. В плеере нажми `L` на вкладке SoundCloud и вставь `<oauth_token> <oauth_refresh_token>` через пробел (или строку `Cookie:` с обоими значениями).

Почему приватное окно: при каждом продлении refresh-токен заменяется, и браузер с плеером не могут делить один вход. По той же причине входи отдельно (в своём приватном окне) на каждом компьютере.

Только `oauth_token` тоже подходит (в любом из видов: `OAuth …`, `Bearer …`, `Authorization:` header, `oauth_token=…`, строка DevTools, JSON-массив), но тогда вход истечёт через 24 часа.

В окне аккаунта `Enter` просто закрывает его, а выход из аккаунта и удаление токена — `Shift+X`.

Сессия хранится в `~/.config/term-player/sc-session` и доступна только тебе. Обращайся с ней как с паролем.

<details>
<summary><b>🎛️ Эквалайзер, Discord Rich Presence и локальные тексты</b></summary>

- **Эквалайзер (`O → Эквалайзер`):** включи клавишей `Enter`, стрелками `←` / `→` выбирай пресет (`Flat`, `Bass Boost`, `Vocal`, `Rock`, `Electronic`, `Acoustic`) или крути полосы от −12 до +12 дБ (сохраняется в `Custom`).
- **Discord Rich Presence (`O → Фоновое управление`):** укажи Application ID из [Discord Developer Portal](https://discord.com/developers/applications) и включи интеграцию. Показывает трек, исполнителя, альбом и таймер; на паузе очищается. По умолчанию выключено.
- **Локальный текст (`T`):** на выделенном локальном треке или в Zen укажи путь к UTF-8 `.lrc`/`.txt` или переключись по `Tab` для вставки текста и сохрани через `F2`. Таймкоды LRC подхватываются сразу.

</details>

<details>
<summary><b>⌨️ Фоновое управление, трей и конфиг хоткеев</b></summary>

- **Windows:** системная медиапанель (SMTC), медиаклавиши и кнопки гарнитуры работают в фоне. В `O → Фоновое управление` можно переназначить сочетания и включить трей (`F8` скрывает/возвращает классическую консоль; в Windows Terminal меню трея активно без скрытия общего окна).
- **Linux:** медиаклавиши работают через MPRIS2 (например, `playerctl --player=music_cli play-pause`, `next`, `previous`). При отсутствии D-Bus плеер продолжает работать штатно.
- **macOS:** медиаклавиши в терминалах с поддержкой протокола Kitty, Discord RPC через локальный сокет.
- **Восстановление ЦАП:** при отключении устройства плеер автоматически переключается на системный выход и сохраняет позицию локального трека.

| Поле в `config.json` | По умолчанию |
|---|---|
| `global_hotkeys_enabled` | `true` |
| `hotkey_play_pause` | `Ctrl+Alt+Space` |
| `hotkey_next` | `Ctrl+Alt+Right` |
| `hotkey_previous` | `Ctrl+Alt+Left` |
| `tray_enabled` | `true` (Windows) |

Поддерживаются модификаторы `Ctrl`, `Alt`, `Shift`, `Super` (`Win`) и клавиши `Space`, стрелки, `A`–`Z`, `0`–`9`, `F1`–`F12`, `MediaPlayPause`, `MediaNext`, `MediaPrev`.

</details>

<details>
<summary><b>🧹 Кэш и удаление</b></summary>

- `music --cache-info` — пути и размеры настроек, индекса, кэша текстов и скачанных треков.
- `music --clear-cache` — очистка индекса библиотеки и кэша текстов (перед очисткой закрой другие копии плеера).
- **Обновление из скачанного EXE.** Запусти `.\install.ps1 -LocalExe "C:\Downloads\music.exe"`. Для сверки с SHA-256 релиза добавь `-Sha256 <хеш>`.
- **Удаление Windows.** `.\install.ps1 -Uninstall` удаляет установленную команду и сохраняет данные. `.\install.ps1 -Uninstall -PurgeData` также удаляет настройки, сессии, кэш и импортированные плейлисты.
- **Удаление Linux / macOS:** `sh install.sh --uninstall` (добавь `--purge-data` для очистки данных).
- **Удаление Arch:** `sudo pacman -Rns music-cli`.

Локальная музыка и скачанные треки при удалении не трогаются.

</details>

<details>
<summary id="сборка-из-исходников"><b>🛠️ Сборка из исходников (Linux, macOS, Termux)</b></summary>

**Linux (ARM64 и другие архитектуры):**
Нужны Rust (`cargo`), C-компилятор, `pkg-config` и заголовки ALSA:
- Debian / Ubuntu: `sudo apt install libasound2-dev pkg-config`. Для нативного пакета установи `dpkg-dev` и запусти `sh scripts/build-deb.sh`. Пакет появится в `target/deb/`.
- Fedora: `sudo dnf install alsa-lib-devel pkgconf-pkg-config`
- Arch: `sudo pacman -S alsa-lib pkgconf`

```sh
cargo build --release --locked
install -Dm755 target/release/term-player "$HOME/.local/bin/music"
```

**macOS:**
Установи [Rust](https://rustup.rs/) и Command Line Tools:
```sh
xcode-select --install
./scripts/build-macos.sh
```
Для кросс-сборки Intel на Apple Silicon: `CARGO_TARGET=x86_64-apple-darwin ./scripts/build-macos.sh --no-install`.

**Termux (Android CLI):**
Инструкция и скрипт `scripts/build-termux.sh` — в [docs/TERMUX.md](docs/TERMUX.md).

</details>

---

## Участники и форки сообщества

- [@Semy0nBu](https://github.com/Semy0nBu) — исправления YouTube cookies, yt-dlp, ICY-радио, кликабельных вкладок, предзагрузки и фильтров F7 ([PR #21](https://github.com/noobsera13-hash/music-cli/pull/21))
- [@voksed](https://github.com/voksed) ([Prime CD](https://github.com/voksed/prime-cd-music-player)) — протоколы VK Музыки и Яндекс Музыки, мобильные тексты, визуализаторы и импорт плейлистов
- [@pacchetto](https://github.com/pacchetto) ([music-cli-lite](https://github.com/pacchetto/music-cli-lite)) — интеграция Spotify Premium через `librespot`
- [@sa1f3r](https://github.com/sa1f3r) ([my-music-cli](https://github.com/sa1f3r/my-music-cli)) — Braille-осциллограф, векторскоп, кольцо и идеи по скорости/фокусу Android
- [@tarilka0gg](https://github.com/tarilka0gg) ([mcli](https://github.com/tarilka0gg/mcli)) — передача обложек в MPRIS (`mpris:artUrl`) и оптимизации
- [@Pe4enka41](https://github.com/Pe4enka41), [@ivluk4](https://github.com/ivluk4), [@sujoke](https://github.com/sujoke), [@kopop2000](https://github.com/kopop2000), [@uncelsem](https://github.com/uncelsem) — наблюдатель библиотеки, Discover SoundCloud, нормализация, диагностика yt-dlp и упаковка
- [@obezglavlen](https://github.com/obezglavlen) — поддержка macOS ([PR #12](https://github.com/noobsera13-hash/music-cli/pull/12))
- [@mijock](https://github.com/mijock) — обработка HTTP 403 при старте YouTube-потока ([PR #15](https://github.com/noobsera13-hash/music-cli/pull/15))
- [@vrtxm](https://github.com/vrtxm) и [@scitchy](https://github.com/scitchy) — форки Яндекс Музыки и SoundCloud (Rotor, кэш, лента)
- [@xwemi1136-netizen](https://github.com/xwemi1136-netizen) — профиль быстрой сборки для Termux без LTO
- [@Namilsk](https://github.com/Namilsk) — помощь с пакетом Arch Linux ([PR #1](https://github.com/noobsera13-hash/music-cli/pull/1))

Спасибо всем участникам и сообществу Telegram за тестирование, багрепорты и идеи для новых платформ!

---

<p align="center">
  <sub>Слоистые стили обложки рисует библиотека <a href="https://github.com/tarilka0gg/underlay">underlay</a>; её полуразмерные буквы отрисованы из шрифта JetBrains Mono Bold, © The JetBrains Mono Project Authors, по лицензии SIL Open Font License 1.1.</sub>
</p>

<p align="center">
  <sub>Сделано на Rust · Распространяется под лицензией <a href="LICENSE">MIT</a></sub>
</p>
