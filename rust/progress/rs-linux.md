# rs-linux progress

## Done

- App shell (`apps/music-linux`): GApplication single instance, `--headless` (portals off before
  init, `gtk_init_check`), SIGTERM/SIGINT/SIGHUP quit, default icon + prgname — mirrors
  `MusicApplication.swift`.
- Style layer (`src/style.rs`): the CSS verbatim from `Style.css`, forced dark, Inter registered
  through fontconfig (`FcConfigAppFontAddFile`), the accent provider with Swift's hsl/rgb maths
  (tested). `Style.install()` = `style::install()`.
- Merged `qwen/rs-core` (models) — its Cargo.lock taken; build + tests green.
- Test-copy data at `~/.cache/rust-port/rs-linux/{data,config}` (reflink of the real data,
  `remote.*` keys dropped, fresh `remote.id`); reference Swift binary copied to
  `~/.cache/rust-port/rs-linux/bin/music`.

## Blocked / open

- **Nested KWin renders black.** `kwin_core: Rendering a layer failed!` + empty layer list; the
  NVIDIA ICD fails `vkCreateDevice` (ErrorInitializationFailed, driver 620.70.06 on kernel
  7.3.4) and the Intel ICD warns "experimental with Xe KMD". Screenshots of the nested session
  are pure black even for gtk4-widget-factory; the reference Swift app dies with a wayland
  protocol error ("importing the supplied dmabufs failed") unless `GSK_RENDERER=cairo`. The
  12-03 nested kit worked; something on the machine changed since. Visual comparison is parked
  until this is solved (ask the owner / retry after a driver state change). Everything else
  proceeds: the port is checked against the Swift source, screen by screen.
- Kit: `~/.local/share/music-dev/nested-test/` (session.sh now exports
  `VK_ICD_FILENAMES=.../intel_icd.x86_64.json`); test copy under
  `~/.cache/rust-port/rs-linux/`.

## Screen checklist (status: swift-source-verified / pixel-compared)

| Screen | Status |
|---|---|
| app shell: sidebar (sections + Pinned), collapse breakpoint, history buttons | not started |
| Home | not started |
| Library hub / albums / artists / playlists / shows | not started |
| Search | not started |
| Downloads | not started |
| Settings | not started |
| Player bar + full player + queue | not started |
| Lyrics | not started |
| Video | not started |
| Remote/devices | not started |
| Setup page | not started |
| Handoff question dialog | not started |

## Next

1. Read `Navigation.swift`, `Pages.swift`, `GTK/Widget.swift`, `Lists.swift`; port the shell
   (sidebar + split view + breakpoints) on sample data.
2. Port the player bar and the full player layer.
3. Merge rs-core/rs-engine as their APIs land; wire pages.

## How to run

- Build: `cd rust && cargo build -p music-linux`; test: `cargo test -p music-linux`.
- Reference app: `~/.cache/rust-port/rs-linux/bin/music` with
  `XDG_DATA_HOME=~/.cache/rust-port/rs-linux/data XDG_CONFIG_HOME=.../config MUSIC_TEST_COPY=1`.