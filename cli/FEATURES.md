# mcli: the desktop app, feature by feature

Every screen, action and setting of the desktop app (`rust/apps/music-linux`), and where it is
in the terminal. The engine builds each page from the window's own models
(`rust/crates/music-engine/src/local*.rs`), so a feature the window has, the terminal shows the
same way. **[x]** = checked working against an engine test copy by `tests/e2e.py` (the commands,
`--json`) or `tests/tui.sh` (the full-screen app). **[ ]** = built, but not run against the
real server or devices by the tests, for the reason given. **T:** marks a terminal version of
something a terminal cannot show as the window does.

Tabs: Home, Library, Search, Queue, Now, Lyrics, Devices, Settings. Any page opens in the tab
it was opened from (`esc` back); every row has its menu on `m`, every page its actions on `a`.

## Start, sign-in, the engine
- [x] One engine for the window and the terminal, both at once on one queue (checked with the window open)
- [x] `mcli` starts `sonic --headless` when none runs; `mcli doctor`
- [x] Quit: `q` leaves the music playing, `Q` (or `mcli quit`) ends a headless engine
- [ ] Sign in, sign out (`mcli signin`, `signout`): not run, it needs the account's password
- [ ] Offline: saved copies and downloads when the server doesn't answer: not run, the test server stays up
- [ ] Open in the window (`w`, `mcli window ROUTE`): refused cleanly by a headless engine; not run with a display

## Home
- [x] Jump Back In, Made for You, Stations, Recently Played, Recently Added, Most Played, Favourites, Forgotten Favourites, On This Day
- [x] A mix's page, play, shuffle, download; Made for You's list
- [x] Shuffle Library, Refresh
- [x] Edit Home: show and hide shelves, move them, reset
- [ ] New Releases: Get It: listed; not run, it asks for real music
- [ ] Shows Near You: shown when the server has some; none in the test data
- [x] On This Device (downloads, offline)

## Library
- [x] Playlists, Artists, Albums, Tracks, Genres, Folders, Favourites, Recently Added, Downloads
- [x] Stations, Made for You, Rank Songs, Stats, Requests from the hub
- [x] More: Compilations, Soundtracks, Live, Singles & EPs, Record Labels, Moods
- [x] Albums: every sort, by decade, downloaded only, paging
- [x] Artists: filter
- [x] Genres; a genre's albums and songs; Genre Radio
- [x] Tracks: Shuffle All Tracks; Favourites: Shuffle Favourites
- [x] Folders and their contents
- [ ] Library scope (one library or both): offered on a server with more than one; the test server has one

## An album
- [x] Play, Shuffle, Start Radio, Download / remove
- [x] Favourite / Remove Favourite; Rate and Note; Rank Its Songs; Go to Artist
- [x] Details (format, genre, label, released, plays, your score and note), Other Copies, Sonically Similar, About This Album, More by
- [x] The tracks, each with the song menu (discs grouped)

## An artist
- [x] Play, Shuffle, Start Artist Radio, Favourite, Rate and Note, Rank Their Songs
- [x] Top Songs (all of them via See All), albums by kind, Appears On, Similar Artists, Sonically Similar, About

## Playlists
- [x] The list, pinned first; Pin to Top / Unpin
- [x] New Playlist (from songs or empty), Rename, Description, Delete
- [x] Songs: add, remove, move up / down / to top / to bottom
- [x] Play, Shuffle, Start Radio, Download; Save the play queue as a playlist
- [ ] Cover: choose a file, remove: not run, it changes a real playlist's picture

## A song (the song menu, everywhere)
- [x] Play, Play Next, Add to Up Next, Add to Queue
- [x] Add to Playlist, New Playlist
- [x] Favourite / Remove Favourite, Rate and Note
- [x] Download / Remove / Cancel Download
- [x] Go to Album, Go to Artist; Start Radio; Sonic Adventure; Show Similar Tracks; About This Song
- [ ] Get It Lossless, Get the Full Album: the page is there; asking is not run, it fetches real music
- [ ] About This Song: Flag for a fix: not run, it flags the real summary

## Search
- [x] Top Result, Songs, Artists, Albums, Playlists, Lyrics matches
- [x] Recent searches, Clear; Browse Genres, Browse by Decade
- [x] Songs and Albums to Get (Get Music), Music Videos

## Now playing
- [x] Cover (**T:** half-block picture), title, artist, album, Playing From, quality, score, status
- [x] Play / pause, previous, next, seek, skip, Start Over, volume, speed 0.5x–2x, shuffle, repeat off / all / one
- [x] Sleep Timer: minutes, End of Track, End of Album, Turn Off
- [x] Favourite, Guest DJ, Autoplay (Settings)
- [x] Save Play Queue as Playlist, Clear Play Queue, Rank Against the Queue
- [x] Visualizer (**T:** `v`, a spectrum of the live levels in blocks)
- [ ] Video (**T:** Watch in the Window); Change Video: the search is there; choosing is not run, it saves the choice for every device
- [ ] Keep Screen On, Full Screen: window only, they are about the window (Keep Screen On is in Settings)

## The queue
- [x] Back To, Now Playing, Up Next: Play Now, Move to Next, Move Up / Down, Move to End, Remove, Clear
- [x] Autoplay's choices and what each will play; Related (sonically similar, related, comfort zone)

## Lyrics
- [x] Synced lines following the song (the line being sung highlighted, a third of the way down); a line seeks there
- [x] Romanize, Translate to English
- [x] Fix Lyrics: Line Starts Now, time a line, edit, delete, shift, Undo, Cancel
- [ ] Fix Lyrics: Save, and Find Lyrics (LRCLIB): not run, they write lyrics beside the real song

## Devices: Play On
- [x] This computer and every device the engine knows, with what each is doing
- [ ] Play On a device (Move What's Playing / Just Control It), Play Here, Add by Address, pair with a code: not run, they would reach real devices
- [x] Remote control: Allow Control, Name, Address, Connected Now, Paired Devices
- [ ] Forget a paired device: not run

## Scores, picks and notes
- [x] Rate and Note: 0 to 10 in tenths, a note, take back; songs (albums and artists the same way)
- [x] Rank Songs: This One, About the Same, Can't Say, Undo; from Close in Score, Most Played, the queue, an album, an artist
- [x] The ranking, Not Placed Yet; Your Scores

## History and stats
- [x] Stats: Wrapped years, all-time numbers, On Repeat, On the Rise, Cooling Off, New to You, Charts, Top Genres, When You Listen, Most Skipped, By Release Decade, Library Explored
- [x] Charts: week to all time, earlier and later, by plays or minutes, top 10 to 100
- [x] One artist, album or song in the play log; one day; every play
- [x] Wrapped for a year
- [x] Export Listening History

## Downloads
- [x] Albums, playlists, songs; filter; a download's page; Play All, Shuffle All
- [x] Remove, Cancel, Remove All
- [x] Download a song, an album

## Requests and Soulseek
- [x] Requests: the list, one request's page
- [x] Get Music: search; Soulseek: downloads, imports, sharing
- [ ] Ask for music, Pick a Copy, Try Again, Cancel Request: not run, they fetch real music

## Settings
- [x] Server: address, user, status, Test Connection, Sync Now, Check for Updates, About, Version
- [x] Playback: Loudness Leveling, Preamp, Limiter, Sweet Fades, Beat-Matched Fades, Sound Enhancement and its five levels, Autoplay, Album Direction, Skips Shape What Plays, lyrics' Romanize and Translate
- [x] Equalizer: on, presets, preamp, ten bands, Flat, Save Preset, Delete, Import, Export
- [x] Streaming & Caching: qualities, Video Quality, caching, Cache Size, Prefer Downloaded Media, Keep Downloaded, Delete Caches
- [x] Offline & Library: Keep Playlists Offline, Unmetered Only, Keep Favourites Offline, each playlist
- [ ] Sync Now (playlists) and Rescan Library: not run, the first downloads every chosen playlist, the second makes the real server scan
- [x] Experience: Keep Screen On, Show Full Player, Seekbar Style, Background, Shuffle, Quick Skip (**T:** these shape the window; set here for it)
- [x] Edit Home; Sonic Analysis status
- [x] Server API: the keys and what each may do
- [ ] Server API: Make a Key, Revoke: not run, they change the real server's keys
- [x] Diagnostics: pending, sync, the log, Clear Log, Rebuild Daily Mixes
- [ ] Send Logs: not run, it posts a report to the real server

## The command line
- [x] Every page as a command (`mcli open ROUTE` and a name for each), `--json` on all of them
- [x] Every row (`mcli act ROUTE N [ACTION]`, `mcli menu ROUTE N`) and every action (`mcli do`)
- [x] `mcli events`: the engine's live stream
- [x] `mcli doctor`

## How light (measured on a Linux server against the engine test copy, 80x24)

| | the Python mcli (round 2) | mcli now |
|---|---|---|
| on screen | 0.15 s warm / 0.53 s cold just to import the TUI, before any drawing | 15–25 ms to the first frame with Home on it |
| memory | 41 MB after the imports alone | 1.6–1.8 MB |
| idle CPU | (polling Textual app) | 0% paused, 0.1% playing (the bar's clock, once a second) |
| on disk | 51 MB of libraries | one 0.9 MB static binary |
