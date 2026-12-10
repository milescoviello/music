# mcli — the Music app in a terminal

One app, two faces. The desktop app's engine (`music`: playback, the queue, sync, downloads,
the device link) is the player; its window and `mcli` both drive it. Either runs without the
other, or both at once on the same queue and song. Every screen of the desktop app is in the
terminal, built by the engine from the same models the window uses, so the two never differ
(the list is in [FEATURES.md](FEATURES.md)).

`mcli` is one static binary, under a megabyte, with no runtime dependencies: the full-screen
app is on screen in a few tens of milliseconds and sits at under 2 MB of memory and no CPU
while nothing changes.

## Install

```sh
cd cli && cargo build --release --target x86_64-unknown-linux-musl
install target/x86_64-unknown-linux-musl/release/mcli ~/.local/bin/
```

`mcli` finds the engine through `engine.json`
(`$XDG_RUNTIME_DIR/com.milescoviello.Music/engine.json`, or `$MUSIC_APP_ENGINE`). With none
running it starts `sonic --headless` (`$MUSIC_APP_BIN` to use another build). No key or setup
of its own: it uses the app's sign-in.

## The full-screen app

`mcli` (or `mcli tui`). Tabs across the top: Home, Library, Search, Queue, Now, Lyrics,
Devices, Settings; the player at the bottom.

| key | does |
|---|---|
| `1`–`8`, `tab` | the tabs |
| `j` `k` `↑` `↓`, `pgup` `pgdn`, `g` `G` | move |
| `enter` | open the row, or do it (play from here, choose, change a setting) |
| `esc` | back |
| `m` | the row's menu: what the window's right-click offers |
| `a` | the page's actions: Play, Shuffle, Start Radio, sort, edit… |
| `/` | search · `:` open any page by its route |
| `space` `n` `p` | play/pause, next, previous |
| `←` `→` | seek 10 s (on a setting: change it) |
| `+` `-` `<` `>` | volume, speed |
| `s` `r` | shuffle, repeat |
| `f` `R` | favourite, rate the song playing |
| `v` | the spectrum · `w` open this page in the window |
| Rank Songs | `enter` This One, `=` About the Same, `x` Can't Say, `u` Undo |
| `q` | quit (the music plays on) · `Q` quit and end a headless engine |

## Commands

Every page and action is a command too, and `--json` prints the engine's JSON for scripts.

| command | example |
|---|---|
| what is playing | `mcli now` |
| play | `mcli play some words` · `mcli play --album NAME` · `--artist NAME` · `--playlist NAME` · `--shuffle` |
| transport | `mcli pause` · `resume` · `toggle` · `next` · `prev` · `seek 1:23` · `seek +10` · `volume 40` · `speed 1.5` · `shuffle on` · `repeat all` |
| the queue | `mcli queue` · `queue add WORDS --next` · `queue move 3 5` · `queue remove 4` · `queue jump 2` · `queue clear` · `queue save NAME` |
| pages | `mcli home` · `library` · `albums --sort newest` · `artists` · `playlists` · `genres` · `favourites` · `tracks` · `folders` · `downloads` · `mixes` · `stations` · `stats` · `charts --span year` · `history` · `recap 2026` · `day 2026-12-01` · `scores` · `requests` · `soulseek` · `devices` · `settings playback` · `lyrics` |
| by name | `mcli album NAME` · `artist NAME` · `playlist NAME` · `genre NAME` · `mix 2` |
| any page | `mcli open ROUTE` (routes as `--json` shows them: `album/<id>`, `albums?sort=newest`, …) |
| any row | `mcli act ROUTE N` (Enter on row N) · `mcli act ROUTE N "Play Next"` · `mcli menu ROUTE N` |
| any action | `mcli do ACTION key=value …` |
| your opinions | `mcli like` · `unlike` · `rate 8.7` · `rate 7 --album` · `rate none` · `note WORDS` · `rank` · `rank a` · `rank undo` |
| more | `mcli radio [WORDS]` · `sleep 30` · `sleep track` · `dj NAME` · `playon NAME --move` · `here` |
| settings | `mcli settings PAGE` · `mcli set audio.limiter off` (keys: `mcli settings PAGE --json`) |
| the rest | `mcli signin ADDRESS USER PASSWORD` · `signout` · `events` · `window [ROUTE]` · `doctor` · `quit` |

## Tests

- `cargo test`: the terminal drawing, keys and text widths.
- Against an engine test copy (`MUSIC_TEST_COPY=1 MUSIC_AUDIO=null sonic --headless`, in a
  container or its own runtime folder, never a desktop session):
  `MCLI=target/…/mcli python3 tests/e2e.py` (every workflow through `--json`),
  `sh tests/tui.sh` (the full-screen app typed into a pseudo-terminal),
  `python3 tests/measure.py MCLI` (first frame, memory, idle CPU).

## Troubleshooting

`mcli doctor` says what works. "couldn't start sonic --headless": no engine is up and the
desktop app isn't installed where `mcli` looks; open the app, or set `MUSIC_APP_BIN`. An engine
older than `/v1/local` answers 404 to its pages: update the desktop app.
