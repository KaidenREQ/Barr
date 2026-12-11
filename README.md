# Dynamic Island for Windows 11 (Rust)

A black, liquid-glass pill pinned to the top-center of the primary monitor. It shows the clock, the current song (Spotify first, any SMTC player as fallback) and an animated pet. Hover or click to expand with a spring animation; it collapses when idle.

**v0.2 adds:** Pomodoro/countdown timer in the pill, battery peek, volume HUD (replaces the Windows popup), pet that dances to the beat, notification bump + customizable sounds, stand-up and late-night sleep reminders, offline Muslim prayer times, and a custom timezone.

## Why this approach
Raw Win32 (`windows-rs`) + a **layered window** (`UpdateLayeredWindow`, per-pixel alpha) rendered on the CPU with **tiny-skia** (vector shapes) and **ab_glyph** (text, Segoe UI). `egui`/`iced` fight you on per-pixel transparency, no-focus-steal and tray integration; this stack gives exact control with a tiny binary. The frame timer only runs fast while something animates and drops to 4 ticks/second when idle. Media updates are SMTC **events**, never polling.

## New in 0.2

| Feature | How it works |
|---|---|
| **Timer / Pomodoro** | Tray → *Timer / Pomodoro*: start a Pomodoro (25/5, long break 15 every 4th) or a 5-60 min countdown. The collapsed pill shows the countdown in the middle (accent for focus, green for breaks) with a progress line along the bottom. Expanded view: click the timer chip (bottom-left) to pause/resume. Phase end = notification + sound. |
| **Battery peek** | Pill grows and shows plug-in / unplug / "Battery low" (default at 20 %, `battery_low_percent`). Fires once per discharge, re-arms after charging. No battery (desktop PC) = nothing happens. |
| **Volume HUD** | Volume or mute change (keys, mixer, anything) shows a speaker icon, bar and percent in the peek pill (an overlay when expanded). `hide_windows_volume_osd` also hides the stock flyout, see limits below. |
| **Pet follows music** | Reads the output peak meter of the default playback device, so it works for Spotify, YouTube, games, anything. The pet hops and squashes on beats, sways with loudness, floats music notes; the equalizer bars follow the real level too. Toggle: tray → *Pet dances to music*. |
| **Notification bump** | A notification peeks for 4.5 s (title + icon), then the pill stays slightly bigger with a red dot while the pet shakes and wears a "!" badge. Hover/click opens the full message page; click to dismiss (collapsing after reading also dismisses). |
| **Notification sounds** | Tray → *Notifications & HUD → Notification sound*: Chime, Bell, Ding, Soft, Pulse (generated in memory, no files), Windows system sounds, or Silent. Any `.wav` path works in config. Per-category overrides: `sound_timer`, `sound_reminder`, `sound_prayer`, `sound_battery`. `notif_volume` scales the built-in sounds. |
| **Reminders** | Tray → *Reminders*, each independently toggled. Stand-up every `stand_every_mins` (120). Between `sleep_from_hour` (23) and `sleep_until_hour` (5) it nags about sleep every `sleep_every_mins` (30) instead, immediately when the night window starts. 26 stand-up and 28 sleep messages, randomly combined with 8 titles each, never the same line twice in a row. |
| **Prayer times** | Tray → *Prayer times* (off by default). Offline astronomical calculation, no internet. Choose location (Palembang, Jakarta, Bandung, Yogyakarta, Surabaya, Medan, Makassar, Jayapura, Kuala Lumpur, Mecca, or any `latitude`/`longitude` in config), method (Kemenag by default, MWL, Umm al-Qura, Egypt, ISNA, Karachi) and Hanafi Asr. Notifies at each prayer and `prayer_remind_before_mins` (10) before. Next prayer shows on the idle page and in the bottom row when under an hour away. `prayer_names`: `"id"` (Subuh, Dzuhur, Ashar, Maghrib, Isya) or `"en"`. `prayer_adjust_mins` adds ihtiyat minutes. |
| **Timezone** | Tray → *Timezone* or `"timezone"` in config: `system`, `WIB`, `WITA`, `WIT`, `UTC`, `UTC+7`, `+05:30`, `GMT-5`... It drives the clock, the reminders' night window and the prayer times. |

### New config keys
`width_peek`, `height_peek`, `timezone`, `pomodoro_focus_mins`, `pomodoro_short_break_mins`, `pomodoro_long_break_mins`, `pomodoro_long_break_every`, `pomodoro_auto_next`, `battery_peek`, `battery_low_percent`, `volume_hud`, `hide_windows_volume_osd`, `pet_follow_music`, `notif_sound`, `notif_volume`, `sound_timer`, `sound_reminder`, `sound_prayer`, `sound_battery`, `stand_reminder`, `stand_every_mins`, `sleep_reminder`, `sleep_every_mins`, `sleep_from_hour`, `sleep_until_hour`, `prayer_enabled`, `city`, `latitude`, `longitude`, `prayer_method`, `prayer_hanafi`, `prayer_adjust_mins`, `prayer_notify`, `prayer_remind_before_mins`, `prayer_names`.

### Limits of the new features
- **Windows volume popup:** there is no official API to disable it. The app hides the flyout windows (`NativeHWNDHost` / `XamlExplorerHostIslandWindow`, small and visible) for ~1.5 s after each change. Because volume is sampled every 80 ms, the stock popup can flash for a moment on some builds. If it doesn't work on yours, set `hide_windows_volume_osd` to `false`.
- **Windows notifications from all apps** (browser, WhatsApp, Teams, Discord, ...) are mirrored by reading Windows' own notification database (`%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`) from a private copy about every 0.4 s; it also works while Focus Assist hides the banner. The file is undocumented, so a future Windows update could change it; the app then falls back to detecting the toast window (`mirror_debug: true` logs candidates to `island.log`). Toggle: tray → *Show Windows notifications*. Windows still shows its own toast too. No sound is added for mirrored notifications.
- Prayer times are calculated, so they can differ by a minute or two from your local mosque or Kemenag table; use `prayer_adjust_mins`. Adzan audio: set `sound_prayer` to a `.wav` path.
- Volume and the peak meter are polled (80 ms idle, 33 ms while music plays or a HUD is up); the SMTC media updates stay event-driven.

## Added after 0.2: look, pages, dock, shelf and more

| Feature | How it works |
|---|---|
| **Pure black style** | `"style": "black"` (default) = solid `#000` like the iPhone Dynamic Island, no gloss or glow. `"glass"` restores the old look. Tray → *Pure black style*. |
| **Swipe pages** | Expanded island has 4 pages: **Music · Tools · Dock · Shelf**. Swipe with a click-drag, a two-finger horizontal touchpad scroll, or the mouse wheel; the dots at the bottom are clickable. |
| **Dock** | Drop an app / shortcut (`.exe .lnk .url .bat`) on the island to pin it; click an icon to launch it (or focus it if running). Right-click a pinned icon to unpin. The **OPEN** row lists running windows; click to bring one to the front. |
| **Shelf** | Drop any other file or folder to park it (up to 8). Click to open, right-click to remove. While you drag something over the island it opens a drop zone. Dragging items back *out* is not supported. |
| **Tools page** | Pomodoro / pause / stop buttons, today's focus sessions, minutes and streak, next prayer, latest note. |
| **Notes** | Tray → *Notes, shelf & dock* → *Save clipboard as note*. |
| **Mute apps** | Tray → *Notifications & HUD* → *Muted apps*: every app that has sent a notification appears; check it to silence it on the island. |
| **Hide in fullscreen** | Hidden while a fullscreen game / video / presentation is in front (`fullscreen_autohide`). |
| **Camera / mic dots** | Green / orange dot in the pill (plus a peek) while an app is using the camera or microphone, read from Windows' privacy consent store. |
| **Hotkey** | `Win+Alt+I` (config `hotkey`, `""` to disable) expands / collapses the island. |
| **Peeks** | Caps / Num Lock, internet connected / lost, and optionally clipboard text (`clipboard_peek`, off by default; password-manager copies are skipped). |
| **Prayer countdown** | Within `prayer_countdown_mins` (30) the pill shows e.g. `Ashar 12m`. |
| **Sunnah and Ramadan** | Dhuha (30 min after sunrise), Tahajud (start of the last third of the night), Monday / Thursday fasting (evening before). `ramadan_mode`: `auto` (Hijri calendar, can be off by a day because Indonesia uses sighting) / `on` / `off`: sahur notice `sahur_before_mins` before Fajr, "time to break your fast" at Maghrib, `Buka 12m` in the pill. |
| **Water reminder** | Tray → *Reminders* → *Drink water reminder* (every `water_every_mins`, default 90). |
| **Pomodoro stats** | Saved in `%APPDATA%\DynamicIsland\state.json` (with notes and shelf). |

Not included: weather and calendar agenda (need an online API / calendar access), download progress, Bluetooth peek.

## Build on GitHub (no local Rust needed)

1. Create a repository and push this folder (`git init && git add . && git commit -m init && git push`).
2. Open the **Actions** tab. Every push runs **core-tests** (Linux) and **windows** (tests + release build).
3. Download `dynamic-island-windows.zip` from the run's **Artifacts**.
4. To publish a release page: `git tag v0.3.0 && git push --tags`. The workflow attaches the zip and its SHA-256.

If the build fails, open the failed step in the run log and send me the error text.
The first successful run generates `Cargo.lock`; commit it for reproducible builds.

## Synced lyrics

Downloaded in the background from **LRCLIB** (then **NetEase** as fallback), matched by artist, title, album and duration, and cached in `%APPDATA%\DynamicIsland\lyrics\`. The current line replaces the album line on the Music page and, while playing, also shows in the collapsed pill (`lyrics_in_pill`). With `lyrics_grow` (tray: *Grow island to fit lyrics*, on by default) the collapsed island gets larger text (`lyrics_font_size`, 15) and grows wider and taller (`lyrics_grow_height`, 12 px) to fit each line, then shrinks back when the song stops. Tune timing with `lyrics_offset_ms` (positive = earlier). Turn it off in the tray (*Synced lyrics*) or with `"lyrics": false`: the artist and title of each new song are sent to those services. No lyrics for a song = nothing is shown. Source order: `lyrics_sources`.

## Prerequisites
- Windows 11, Rust via [rustup](https://rustup.rs) (MSVC toolchain `x86_64-pc-windows-msvc`)
- Visual Studio Build Tools with the "Desktop development with C++" workload and the Windows 11 SDK

## Build, run, test
```
cargo build --release     # target\release\dynamic-island.exe
cargo run                 # debug build with a console
cargo test                # unit tests (pure logic, no Windows APIs touched)
```
GitHub: push this folder; `.github/workflows/build.yml` runs `cargo test` + `cargo build --release` on a Windows runner and uploads the `.exe` as an artifact.

## Using it
- Hover (or click) the pill to expand. Click the pet for a happy bounce and hearts. Leave it alone and it falls asleep.
- Expanded controls: previous / play-pause / next. A new song while playing makes the island peek open for ~2.6 s.
- Tray icon: left click = show/hide. Right click = timer, reminders, prayer times, timezone, notifications & HUD, pet, colors, start with Windows, edit settings, exit.
- Settings: `%APPDATA%\DynamicIsland\config.json` (created on first run, **reloaded live every 2 s**). Log: `island.log` next to it.

### config.json keys
`accent`, `pet` (cat|blob|ghost), `pet_color`, `width_collapsed`, `height_collapsed`, `width_expanded`, `height_expanded`, `corner_radius`, `glass` (0-1), `shadow` (0-1), `top_offset` (0 = flush with the screen top), `spring_stiffness`, `spring_damping`, `hover_delay_ms`, `collapse_delay_ms`, `show_pet`, `show_date`, `show_equalizer`, `show_art`, `use_24h`, `show_seconds`, `sleep_after_secs`. Missing keys use defaults; bad values are clamped.

## Project structure
```
Cargo.toml
.github/workflows/build.yml   CI: test + build + upload exe
src/
  lib.rs          crate `island_core` (platform-independent, unit-tested)
  select.rs       SMTC session choice: Spotify -> current -> playing -> first
  clock.rs        time/date formatting
  pet.rs          pet kinds + state machine (idle/hover/happy/sleep)
  spring.rs       damped spring for expand/collapse
  track.rs        TrackInfo snapshot + progress
  autostart.rs    start-with-Windows logic behind the RunKey trait
  timer.rs        Pomodoro / countdown state machine
  battery.rs      plug / unplug / low detection
  rhythm.rs       peak meter -> loudness + beat pulse
  notice.rs       notification queue
  reminder.rs     stand-up / sleep reminders + randomized text
  prayer.rs       offline prayer-time calculation + notifier
  tz.rs           timezone parsing, civil date math
  sound.rs        synthesized notification sounds, sound names
  config.rs       config.json, palettes, logging
  main.rs         entry point (binary)
  app.rs          window, DIB surface, timers, input, tray commands, DPI/monitor changes
  sys.rs          fullscreen, lock keys, network, clipboard, hotkey, drag & drop, icons, running windows
  privacy.rs      camera / microphone in-use detection
  hijri.rs, hotkey.rs, store.rs   Hijri date, hotkey parsing, stats / notes / shelf persistence
  toast.rs        mirrors Windows toasts (notification database + window-watch fallback)
  toastxml.rs     toast XML / app-name parsing
  audio.rs        Core Audio volume + peak meter, battery, sound playback, volume-popup hider
  media.rs        SMTC thread: event subscriptions, art decode, transport commands
  render.rs       all drawing: glass pill, text, pets, equalizer, controls
  tray.rs         tray icon + menu
  winreg_key.rs   real HKCU\...\Run implementation
```

## Architecture
1. `app.rs` owns one `App` (stored in the window's user data). Timers: frame (adaptive 16/33/66/250 ms), hover delay, collapse delay, config check (2 s, also re-asserts topmost).
2. `media.rs` runs on its own MTA thread. SMTC events call `Core::refresh`, which stores a `TrackInfo` in `MediaShared` and posts `WM_MEDIA`; the UI thread copies it and builds the art pixmap only when the song changes.
3. `render.rs::draw` paints shadow, glass body, bloom, gloss, content (cross-faded collapsed/expanded layers clipped to the pill), specular sweep and rim light into a pixmap. `app.rs` converts it to premultiplied BGRA and calls `UpdateLayeredWindow`.
4. Errors are `Result`-propagated and logged; a missing session, art, font, registry write failure or monitor change never panics.

## Customizing
- Look: constants in `render::draw`, `collapsed`, `expanded`.
- Pets: `render::draw_pet` (unit-space vector shapes) + `PetKind` in `pet.rs`.
- Palettes: `ACCENTS` / `PET_COLORS` in `config.rs`.

## Known limits
- Glass is simulated (gloss, rim light, bloom); it does not refract or blur the desktop behind it.
- Always at top-center of the primary monitor, independent of taskbar position. Exclusive-fullscreen apps can cover it.
- Needs `segoeui.ttf` in `C:\Windows\Fonts` (standard on Windows 11); without it text is skipped.
