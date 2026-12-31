# Twitch Ghost Overlay

A transparent Twitch chat overlay for Windows. Chat floats over your game, and your mouse clicks go straight through it.

Current version: **v2.3.4** — native Rust, portable `.exe`, no installer.

[English](#english) · [Русский](#русский)

---

## English

### What it is

Twitch Ghost Overlay is a small native app — about **6 MB**, zero browser engines, no Electron. Idle CPU/GPU use is basically nothing.

- **Anonymous IRC, no tokens.** Type a channel name and it connects to public Twitch IRC. No login, no OAuth, no API keys.
- **7TV, BTTV and FFZ emotes.** Animated emotes and channel stickers render right inside the message cards.
- **Click-through overlay.** Always on top, never steals focus, clicks pass into the game.
- **Chat filters.** Hide known bots, add your own bot list, filter by role (everyone / followers+ / subs+ / mods), pick how emotes render, ignore specific users.
- **Highlighting and stats.** Keyword highlights, message and activity counters.
- **Channel check.** Before connecting it verifies the channel exists on Twitch, so you get a real error instead of a silent hang.

### Quick start (3 steps)

1. **Download** the `TwitchGhostOverlay-vX.Y.Z-Rust-Recommended-win64.zip` from [GitHub Releases](https://github.com/tailogs/Twitch_Ghost_Overlay/releases/latest).
2. **Enter the channel** name (case doesn't matter).
3. **Connect.** The button turns red and reads *Disconnect* once you're in.

Unzip anywhere and run `TwitchGhostOverlay.exe`. Then open **Settings** to tune theme, font, sizes, animations, FPS and overlay position — everything saves automatically next to the `.exe`.

### Tray and hotkeys

- **Left click** the tray icon — show/hide the control panel.
- **Right click** — menu: show/hide overlay, toggle click-through, switch theme, quit.
- Settings, filters, stats and logs stay local, in the same folder. Nothing is sent anywhere.

### Game compatibility

Windows transparent overlays only work when the game runs in **Borderless Windowed** or **Windowed** mode. In **Exclusive Fullscreen** the game takes the display output directly and draws past the Windows compositor, so no external window can sit on top of it — that would require injecting a DLL into the game process, and this app deliberately doesn't do that (anticheat, stability, safety).

**Older DirectX 8/9 games** (like *X2: The Threat*) are the usual culprits. Quick free fixes:

- **Borderless Gaming** — simplest: run the game windowed, let the tool stretch it fullscreen. Overlay shows up immediately.
- **dgVoodoo2** — drop its config and DLLs next to the game `.exe`. Wraps old DX8/9 calls onto DX11/12 so borderless works properly.
- **DxWnd** — launch the game through DxWnd, enable *Windowed* / *Fake fullscreen*. Good for very old titles with no windowed mode at all.
- **Special K** — universal mod framework: turn on *Borderless / Fullscreen Borderless* for that game. Bonus FPS cap and HDR fixes.

After switching to borderless or windowed, the overlay draws normally, click-through keeps working, and the game keeps focus.

### For developers

Rust + `egui`/`eframe` (rendering via `glow`) + Win32 API. All source lives in `rust-app/src/`.

| Module | Job |
| --- | --- |
| `main.rs` | Entry point, Tokio runtime, background threads (animations, event batching) |
| `app.rs` | eframe app, control panel, tabs, autosave |
| `overlay.rs` | Transparent overlay drawing, message cards, emotes |
| `irc.rs`, `irc_handlers.rs`, `irc_parse.rs` | Anonymous IRC client, IRCv3 tag parsing, USERNOTICE |
| `http.rs` | Network: emotes, clips, translation, update and channel checks |
| `ui_*.rs` | UI tabs (Connection, Filters, Settings, Links, Logs, Stats, About) |
| `ui_common.rs` | Shared palette, cards, buttons, rich tooltips |
| `config.rs`, `theme.rs` | JSON configs and themes |
| `win32.rs`, `tray.rs` | Win32 windows (click-through, topmost), system tray |

**Requirements:** Rust `stable` with the `x86_64-pc-windows-gnu` target, plus MSYS2 / MinGW-w64 (`gcc`, `ar`, `windres`).

```powershell
cd rust-app
cargo +stable-x86_64-pc-windows-gnu check
cargo build --release --target x86_64-pc-windows-gnu
```

Output: `rust-app\target\x86_64-pc-windows-gnu\release\twitch-ghost-overlay.exe`.

**Releases** are automated with **GitHub Actions** (`.github/workflows/release.yml`): pushing a tag builds the release `.exe`, packs the archive and publishes the GitHub Release.

### Author

**Tailogs** — developer and maintainer.

- GitHub: [tailogs](https://github.com/tailogs)
- Projects and ways to support: [tailogs.github.io](https://tailogs.github.io)

### License

MIT

---

## Русский

### Что это

Twitch Ghost Overlay — прозрачный оверлей Twitch-чата для Windows: чат висит поверх игры, а клики мыши проходят сквозь него в игру.

Версия **v2.3.4**. Нативное приложение на Rust: portable `.exe`, около **6 МБ**, без браузерных движков. В простое почти не ест CPU/GPU.

- **Анонимный IRC без токенов.** Вводите имя канала — подключение к публичному Twitch IRC. Без логина, OAuth и API-ключей.
- **Смайлы и стикеры 7TV, BTTV, FFZ.** Анимированные эмодзи и стикеры канала прямо в карточках сообщений.
- **Click-through.** Окно всегда сверху, не забирает фокус, клики уходят в игру.
- **Фильтры чата.** Скрытие известных ботов, свой список ботов, фильтр по роли (все / фолловеры+ / сабы+ / модеры), режимы отображения смайлов, игнор-лист пользователей.
- **Подсветка и статистика.** Хайлайт ключевых слов, счётчики сообщений и активности.
- **Проверка канала.** Перед подключением проверяется, что канал существует, — понятная ошибка вместо тихого зависания.

### Быстрый старт (3 шага)

1. **Скачайте** `TwitchGhostOverlay-vX.Y.Z-Rust-Recommended-win64.zip` из [GitHub Releases](https://github.com/tailogs/Twitch_Ghost_Overlay/releases/latest).
2. **Введите канал** (регистр не важен).
3. **Подключитесь.** После соединения кнопка станет красной и будет называться «Отключиться».

Распакуйте в любую папку и запустите `TwitchGhostOverlay.exe`. Дальше — вкладка **«Настройки»**: тема, шрифт, размеры, анимации, FPS, позиция оверлея. Всё сохраняется само рядом с `.exe`.

### Трей и горячие клавиши

- **Левый клик** по иконке в трее — открыть/скрыть панель управления.
- **Правый клик** — меню: показать/скрыть оверлей, включить/выключить click-through, сменить тему, выход.
- Настройки, фильтры, статистика и логи лежат локально, рядом с программой. Никуда не отправляются.

### Совместимость с играми

Прозрачный оверлей работает, только если игра запущена в **Borderless Windowed** или **Windowed**. В **Exclusive Fullscreen** игра забирает вывод напрямую и рисует мимо композитора Windows — внешнее окно физически не может оказаться сверху. Для этого нужна инъекция DLL в процесс игры, а приложение намеренно этого не делает (античиты, стабильность, безопасность).

Чаще всего мешают **старые игры на DirectX 8/9** (например, *X2: The Threat*). Бесплатные решения:

- **Borderless Gaming** — проще всего: запустить игру в окне и растянуть на весь экран. Оверлей сразу появится.
- **dgVoodoo2** — положить конфиг и DLL рядом с `.exe` игры. Обёртка переводит старый DX8/9 на DX11/12, и borderless работает как надо.
- **DxWnd** — запуск игры через DxWnd, включить *Windowed* / *Fake fullscreen*. Для совсем древних проектов без оконного режима.
- **Special K** — универсальный мод-фреймворк: включить *Borderless / Fullscreen Borderless* для конкретной игры. Заодно FPS-лимит и HDR-фиксы.

После переключения в borderless/windowed оверлей рисуется штатно, click-through продолжает работать, фокус игры не теряется.

### Для разработчиков

Rust + `egui`/`eframe` (рендер через `glow`) + Win32 API. Исходники — в `rust-app/src/`.

| Модуль | За что отвечает |
| --- | --- |
| `main.rs` | Точка входа, рантайм Tokio, фоновые потоки (анимации, батчинг событий) |
| `app.rs` | eframe-приложение, панель управления, вкладки, автосохранение |
| `overlay.rs` | Отрисовка прозрачного оверлея, карточки сообщений, смайлы |
| `irc.rs`, `irc_handlers.rs`, `irc_parse.rs` | Анонимный IRC-клиент, разбор тегов IRCv3, USERNOTICE |
| `http.rs` | Сеть: эмодзи, клипы, перевод, проверка обновлений и канала |
| `ui_*.rs` | Вкладки интерфейса (Connection, Filters, Settings, Links, Logs, Stats, About) |
| `ui_common.rs` | Общая палитра, карточки, кнопки, rich-tooltip'ы |
| `config.rs`, `theme.rs` | JSON-конфиги и темы |
| `win32.rs`, `tray.rs` | Win32-окна (click-through, topmost), системный трей |

**Требования:** Rust `stable` с target `x86_64-pc-windows-gnu` и MSYS2 / MinGW-w64 (`gcc`, `ar`, `windres`).

```powershell
cd rust-app
cargo +stable-x86_64-pc-windows-gnu check
cargo build --release --target x86_64-pc-windows-gnu
```

Готовый файл: `rust-app\target\x86_64-pc-windows-gnu\release\twitch-ghost-overlay.exe`.

**Релизы** собираются через **GitHub Actions** (`.github/workflows/release.yml`): пуш тега → сборка релизного `.exe`, упаковка архива и публикация GitHub Release.

### Автор

**Tailogs** — разработчик и автор проекта.

- GitHub: [tailogs](https://github.com/tailogs)
- Проекты и способы поддержки: [tailogs.github.io](https://tailogs.github.io)

### Лицензия

MIT
