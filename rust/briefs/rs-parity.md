TASK: You are rs-parity. Prove the Rust apps look and act the same as the Swift apps, and get every difference fixed.
Run the reference Swift build and the Rust build side by side with the same test-copy data: Linux in nested KWin
sessions (PORT.md "Seeing the apps"), iPhone in the Duo simulator on the Mac VM (`the server:~/duo-sim/MUSIC-DEV.md`).
Go screen by screen and behaviour by behaviour: every page, menu, dialog, settings page, the player in every state,
queue actions (Play Next, Add to Up Next, Add to Queue, remove, move, shuffle with additions, clear), Autoplay never
stopping, downloads and their sync with server playlists (shared songs kept), lyrics read-along and translations,
stats/recap pages, search, handoff between devices (desktop <-> sim) incl. the move-here/play-separately question,
remote control, mcli against the Rust headless engine (`cli/`), gapless and crossfade (measure on the null sink),
startup with the owner-shaped data (a copy of the Swift app's data dir made with `cp --reflink`, never the original).
Write every difference in rust/PARITY.md (screen/behaviour, expected from Swift, actual in Rust, screenshot paths,
owner) and send each to its owner (wsx agent send --workspace music/<slug> primary "..."); re-check when they say it
is fixed. Owners: rs-core (data, clients, stores), rs-engine (queue, playback logic, remote, stats), rs-player
(sound), rs-linux (Linux UI), rs-ios (iPhone layer). Fix small things yourself when the owner is gone.
START: read rust/PORT.md and the progress files in rust/progress/, then build both Linux apps and open the first
pair of windows.
