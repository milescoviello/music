# sonic — Plex's sonic analysis, for Sonic's library server

The service behind the app's sonic features: Sonically Similar tracks, albums and
artists, Sonic Adventure, the sonic Guest DJs, track radio, mood stations, the seekbar's
loudness shape, and the beats and keys for beat-matched crossfades.

It reimplements what Plex Media Server does — see `docs/SONIC.md` for how that was
found — with our own analysis in Rust (`rust/crates/music-analysis`) and the public MSD
MusiCNN model, which is the network Plex's `Music.tflite` was converted from. Nothing of
Plex is used at runtime.

## What it does

- Reads the library's database (the library server's, which keeps Navidrome's schema;
  read-only) for every track's id, album, artist and file — no credentials.
- Analyses each file once with the Rust worker (`music-analyse`, from
  `rust/apps/music-analyse`): one process on every core at the lowest CPU priority, one
  decode per file. It finds the 50-tag MusiCNN vector, BS.1770 momentary loudness every
  100 ms, beats, tempo and key, and the whole analysis document the apps show: the
  spectrogram, sections, chords, loudness range and peaks, the fingerprint, where the
  voice is, the tags and the summary figures.
- Keeps it all in `data/sonic.db` (SQLite), re-reads the library every six hours, and
  analyses whatever is new or changed. Results are served as they land. FFmpeg reads what
  the worker's decoder cannot (Opus, WMA). A file that takes the worker down is found by
  running the tracks it held one at a time, and marked ("crashed the analyser") instead
  of failing the pass for every track beside it.
- Answers on port 8650. Nearly every endpoint is a GET returning JSON; a track not
  analysed yet is a 404. The writes are the app's Send Logs, shared taste, scores, picks
  and notes, which video a song gets, and lyrics fixed or found in the apps (below).

| Endpoint | Answers |
|---|---|
| `/v1/status` | tracks, analysed, failed, indexed, analysing |
| `/v1/tracks/{id}/levels?points=128` | `{id, hop, levels}` — loudness in LUFS, bucket means; `points=0` for every reading |
| `/v1/tracks/{id}/rhythm` | `{id, bpm, confidence, beats[], startBeats[], endBeats[], startDownbeats[], endDownbeats[], sectionStarts[], key, scale, keyStrength, duration, loudness}`: `sectionStarts` leaves out the first section, which starts with the track; `startBeats` and `endBeats` are the beats in the first and the last 30 seconds, for beat-matched fades, null until [found](#beats-at-the-ends), and `startDownbeats` and `endDownbeats` the ones of them that start a bar |
| `/v1/tracks/{id}/analysis` | the whole analysis document (`music_analysis::Analysis`): loudness, levels, tempo, key, chords, sections, novelty and energy curves, spectrogram, vocals, tags, fingerprint, summary, `bandwidth` (where its spectrum stops: `{"reach": {"kind": "full"|"lossySource"|"upsampled", "cutoff_hz"}}`, `reach` null when too quiet to tell); and under `library`, the library's average loudness and the track's other copies of its recording. `?detail=1` puts the spectrogram in detail in place of the coarse one (`music-analyse detail`, kept under `spectrograms/`) |
| `POST /v1/tracks/analysis` | read-only [batch analysis](#batch-analysis) for up to 100 candidate IDs |
| `/v1/tracks/{id}/bandwidth` | `{"id", "reach"}`: the document's spectrum check alone, 404 until checked. Tracks analysed before the check was part of the analysis are checked once in the background (`music-analyse bandwidth`), at the lowest CPU priority; the library server answers it to the web player as `getSpectrumCheck` |
| `/v1/tracks/{id}/alike?limit=` | more like this: the nearest by sound, in order with the tempo and the key, `{"items": [{"id", "distance", "why": ["a similar sound", "the same tempo", "a neighbouring key"]}]}` |
| `/v1/tracks/duplicates` | `{"groups": [[{"id", "title", "artist"}, ...]]}`: copies of one recording, by their fingerprints, found after each analysis pass |
| `/v1/tracks/voices` | `{"instrumental": [ids], "known": n}`: the tracks mostly without a voice, of the `n` whose voice is known, for the apps' instrumental filter |
| `/v1/tracks/short` | tracks whose audio ends more than 5 s and 5% before the length the library gives (`listed`), with the length decoded (`heard`): files cut off |
| `/v1/tracks/{id}/about?refresh=1` | `{id, title, artist, album, summary{text, basis}, released, writers[], sections[{source, heading, text, url}], notes[{fragment, text, url, reviewed}], links[], unavailable?}` — the About sheet: Genius's About and the song's Wikipedia sections quoted, Genius's notes on lines, and the summary in `data/song-about-summaries/{id}.json`; looked up on first ask, kept in `data/song-about.db` |
| `/v1/albums/{id}/about?refresh=1` | `{id, kind, title, artist, summary{text, basis}, released, sections[{source, heading, text, url}], links[], unavailable?}` — the album page's About: its Genius write-up and Wikipedia sections quoted, and the summary in `data/album-about-summaries/{id}.json` (`basis` "songs" when nothing is written about the album); kept in `data/record-about.db`. `name`/`artist` name an album newer than the last library pass |
| `/v1/artists/{id}/about?refresh=1` | the same for an artist page: Genius, the Wikipedia article's story and style sections (the name's own language's when English has none), and `data/artist-about-summaries/{id}.json` |
| `/v1/about/flags` | `{items[{kind, id, title, artist, note, at}]}` — the About summaries flagged in the apps as needing a fix and not written again since, oldest first. Each About answer above carries `flagged{at, note}` while its flag is open |
| `/v1/tracks/{id}/similar?limit=&exclude_artist=&max_distance=` | nearest tracks |
| `/v1/tracks/{id}/distant?limit=` | related but not close, unplayed first |
| `/v1/tracks/{id}/tags` | the strongest of the 50 tags |
| `/v1/albums/{id}/similar`, `/v1/artists/{id}/similar` | by the mean of their tracks |
| `/v1/path?from=&to=&steps=` | a sonic adventure between two tracks |
| `/v1/radio?seed=a,b&exclude=x,y&limit=` | around the seeds, two per artist at most |
| `/v1/tags`, `/v1/tags/{tag}/tracks` | mood and genre stations |

Lists are `{"items": [{"id", "distance"}]}`, distances cosine (0 identical). Set
`SONIC_TOKEN` to require an `X-Sonic-Token` header.

### Music videos

For the apps' Song | Video switch and Search's YouTube side. A song's
video is found by a YouTube search through yt-dlp, scored for the official upload, and
remembered per song by artist and bare title in `data/videos.db`, so both libraries'
copies of a song share it; a pick made by hand replaces it for good.

| Endpoint | Answers |
|---|---|
| `GET /v1/video/search?q=&limit=` | `{"items": [{id, title, channel, duration, verified, views, artist, song}]}` -- `artist`/`song` are the service's reading of the title, for Add to Library |
| `GET /v1/video/match?artist=&title=&duration=&warm=1` | `{video, manual, offset}`; `video` null when there is none. `warm` opens its streams ahead |
| `PUT /v1/video/match` `{artist, title, video}` | the video this song gets from now on |
| `DELETE /v1/video/match?artist=&title=` | back to the automatic pick |
| `GET /v1/video/{id}/master.m3u8?height=&sound=` | HLS for AVPlayer: every H.264 height up to 1080p, AAC audio; `sound=0` is the picture alone, for a phone showing the video of what another device plays |
| `GET /v1/video/{id}/{itag}.m3u8`, `/v1/video/{id}/{itag}.mp4` | the media playlists, and the relayed bytes (Range) |
| `GET /v1/video/{id}/streams` | the desktop's: the tallest video and the best (Opus) audio, as relayed paths |
| `GET /v1/video/{id}/thumb` | the thumbnail, cached |

There are no ads because none of YouTube's player is involved. YouTube's streams are
fragmented MP4 with their own index (`sidx`), which is all HLS needs: the playlists are
byte ranges of the one file, and the bytes come through the service, since YouTube's
addresses only work from the address that asked for them -- and refuse every request
for the first few seconds (`available_at`), which the relay waits out. Nothing is stored.
yt-dlp is the one outside program, its standalone build started for each question. The image
has one; a newer one is fetched into `data/yt-dlp`, checked against its checksum, when it
fails and weekly at night, since an old one stops working when YouTube changes. Deno runs its
JavaScript challenge.
With `SONIC_TOKEN` set, the media addresses carry it as `?token=`, since a player cannot
add the header.

### Getting music

For the apps' Soulseek side of Search, an artist's records the library lacks, and Add
(`sonic/catalog.py`). The catalog is YouTube Music's (songs and albums for a query) and
MusicBrainz's (an artist's official albums and EPs), each marked `have` when the library
has it, from the tracks sonic already holds. Getting one is not done here: `/v1/grab/*`
is relayed to `music-grab serve` on the host (`SONIC_GRAB_URL`, default
`http://127.0.0.1:8661`), which finds a lossless copy on Soulseek, downloads it, checks it
and adds it. A 503 means it isn't running.

| Endpoint | Answers |
|---|---|
| `GET /v1/catalog/search?q=&limit=` | `{"songs": [{title, artist, artists, album, albumId, seconds, videoId, cover, have}], "albums": [{title, artist, artists, year, type, albumId, cover, have}]}` |
| `GET /v1/catalog/albums/{id}` | `{title, artist, year, tracks, songs: [{title, seconds, have}], have}` |
| `GET /v1/catalog/artist?id=&name=` | `{artist, mbid, albums: [{title, type, year, mbid, have}]}`; `id` is Navidrome's, whose MusicBrainz id is used |
| `GET /v1/grab/health` | `{"ok": true}` when requests can be made |
| `GET /v1/grab/requests` | `{"items": [request]}`, newest first |
| `GET /v1/grab/slskd` | the Soulseek monitor: `slskd` (signed in or not, shares, uploads), `running` jobs, `downloads` by folder (under way first, then the last week), `imports` (checked, copied in, listed) |
| `GET /v1/grab/requests/{id}` | one request, its targets listing every copy found |
| `POST /v1/grab/requests` `{kind, artist, title, library, choose, album, albumId, album_too, year, tracks, length, replace, video_id}` | the request made; an album with `albumId` goes on with its track count |
| `POST /v1/grab/requests/{id}/choose` `{target, choice}`, `/retry`, `/cancel` | the request as it now stands |

### Lyrics fixed in the apps

`POST /v1/lyrics/save` `{id, original, synced, lines: [{start, value}], auth: {u, t, s}}`
writes lyrics timed by hand in the apps back where Navidrome found them
(`sonic/lyricsfile.py`), as LRC, in Navidrome's default order: an `.lrc` beside the song
with its name, which most of the library's lyrics are (Navidrome reads those on every
request, so a fix shows at once); else a `.txt`; else the song's own tags -- every lyrics
tag whose words are `original` and whose timing matches `synced` (Vorbis comments, ID3
`USLT`, MP4 `©lyr`). A file beside the song keeps its headers (`[ti:]`, `[ar:]`...) but
not its `[offset:]`, which the app has put into the times.

`auth` is the app's Subsonic sign-in, and the service asks Navidrome
(`SONIC_NAVIDROME_URL`, default `http://127.0.0.1:4533`) whether it is an admin's. A song's
own file is copied beside itself as a hidden `.<name>.sonic-lyrics`, retagged, checked to
carry the same audio as the original (the frame bytes for FLAC and MP3, a digest of the
encoded packets from `music-analyse checksum` for anything else), and renamed over it; Navidrome's watcher scans the folder again.
It answers `{ok, changed}`, or an error the app shows: 401/403 for the sign-in or a folder
the NAS won't let it write, 404 for a song or file it can't find, 409 when the file's words
aren't `original`, 422 for a file it can't tag. These are the only writes the service makes
to the music, and why its mounts of it are not read-only.

`POST /v1/lyrics/find` `{id, auth}` is for a song with no lyrics: the
same admin check, then LRCLIB, asked the way plexlyrics asked it -- the exact song and
length first, then a search, taking only a recording within 3 seconds of the file's length,
timed lyrics before plain ones. What it finds is written beside the song as `<name>.lrc`
with plexlyrics' headers and `[by:LRCLIB via sonic]`, and returned as `{found, synced,
lines}`; `{found: false, instrumental}` when there is nothing, and nothing is written.
A song that has a lyrics file with words in it already is refused (409).

`/v1/lyrics/search` covers the lyrics files beside the songs as well as the tags' (in
Navidrome's order, a file first), which is most of the library's lyrics: each file's size
and time are kept with its lines in `data/lyric-files.db`, so only a changed file is read
again. Lyrics saved or found through the two endpoints above are searchable at once.

`GET /v1/lyrics/{id}/words` is when each word of the song is sung, from LRCLIB's word
timing: `{id, lines: [{start, end, text, words: [{start, text}]}]}`,
taken only for a recording within 3 seconds of the file's length, kept in
`data/word-timings.db` (a miss is asked about again after a month), and 404 when there is
none. Nothing is written into the music; the apps line the words up against the lyrics they
show (`WordTiming.align`), so a timing fixed by hand is kept.

`POST /v1/lyrics/words/save` `{id, lines: [{start, end, text, words: [{start, end, text}]}],
auth}` keeps words timed by hand in the apps (Time Words), with the same admin check; they
are answered by `/words` before LRCLIB's, each line marked `"source": "manual"`. The apps
then save the lyrics through `/v1/lyrics/save` with each timed line starting at its first
word.

`GET /v1/lyrics/{id}/timing` is where the song's timing came from: `{id, lines, words}`, each
`"manual"` (timed by hand in the apps), `"lrclib"` or, for lines, `"aligner"` (timed against
the audio by a tool that records it in the `line_timing` table of `data/word-timings.db`), or
null when the service doesn't know (lines: the file's own; words: none found). Lines saved
timed through `/v1/lyrics/save` count as timed by hand, which an aligner is to leave alone.
The apps' lyrics menus say when a song was timed by hand.

`music-server fill-lyrics [--limit N] [--delay S]` is Find Lyrics for
the whole library: every recording with no lyrics asked about once, a second apart, its
`.lrc` written beside every copy. What each run did is in `data/lyrics-fill.json`; a miss is
not asked about again for a month. Run it at night.

`music-server scan-damage` reads every file end to end for a megabyte
or more of zero bytes in its audio, after its tags and FLAC metadata: what a copy cut short
and padded out looks like, which no decoder reports. Run at night at the lowest priority
(`ionice -c 3 nice -n 19`); the report is `data/damage-report.json`.

### Library extras

| Endpoint | Answers |
|---|---|
| `GET /v1/library/duplicates` | albums in both libraries, copies weakest first: `{items: [{name, artist, alike, copies: [{albumId, library, format, tracks, plays, size, folder, …}]}]}`. Read-only. |
| `GET /v1/shows` | concerts coming up near `SONIC_SHOWS_PLACE` (latitude,longitude; none by default) within `SONIC_SHOWS_RADIUS` miles by the radar's artists, from Ticketmaster's Discovery API, kept a day. 404 without `SONIC_TICKETMASTER_KEY` and a place, which goes in `.env` beside `compose.yaml`, never in git. |
| `GET /v1/search/aliases` | what the library's names in other languages mean in English, by the id of the song, album or artist, for the apps' search: from Wiktionary's dictionaries (kaikki.org, CC BY-SA), no model. A name is looked up in the language its script is written in, or its song's lyrics are kept in; each language's dictionary is streamed only when there are new words, at most once a day, and only the words found are kept (`data/meanings/`). |

### Scores, picks and notes

His own word on the music, shared by the apps the way the plays and skips are
(the apps' `Opinions` and `OpinionStore`): a score from 0 to 10 in tenths for
a song, an album or an artist, a pick of the better of two songs, a note. Kept as a log in
`data/opinions.db`, each event as the app sent it under its own id, so sending one twice is
harmless; the apps fold it up themselves (the latest word on each thing wins; a pick taken
back counts for nothing). Navidrome keeps whole stars only: the stars a score rounds to are
the app's to set there.

| Endpoint | Answers |
|---|---|
| `POST /v1/opinions` `{device, events: [{id, kind, at, ...}]}` | `{added, seq}`. Kinds: `score` `{item, score?}`, `note` `{item, text}`, `pick` `{a, b, result: a\|b\|tie\|skip, from?}`, `unpick` `{pick}`; an item is `{about: song\|album\|artist, id, title, artist?, album?, albumID?, artistID?, coverArt?, duration?}`. An event is at most 32 KB |
| `GET /v1/opinions?since=&device=&limit=` | the other devices' events after `since`, oldest first: `{events, seq}` |
| `GET /v1/opinions/rated?user=` | everything with stars in Navidrome, for the apps to start from: `{items: [{about, id, stars, title, artist?, album?, albumID?, artistID?, coverArt?, duration?}]}` |

`POST /v1/about/flag` `{kind: "song"|"album"|"artist", id, note?, title?, artist?, clear?}` is the apps'
"Flag for a fix" on an About summary, kept in `data/about-flags.json`; `clear` takes it back. A flag closes by
itself once the summary's file is written again after it. Answers `{flagged}`.

`POST /v1/logs` takes the plain-text report from the app's Diagnostics → Send Logs and
keeps it as `data/logs/<UTC time>-<source>-<random>.txt`, where `source` is the app's
`X-Log-Source` ("ios", "linux-<host>"). It answers 201 with `{"name"}`. A report is at
most 1 MB (413 beyond), and only the newest 100 are kept, so the folder stays under
about 100 MB whoever sends to it. The newest report is the last name in sort order:

```sh
ls ~/sonic/data/logs | tail -1
```

### Batch analysis

`POST /v1/tracks/analysis` with the usual Sonic token when configured, or
`POST /v2/sonic/tracks/analysis` with read scope. Send JSON such as
`{"ids":["b","a","c"]}`. Supply 1–100 nonblank string IDs without control characters
(repeats count toward the limit), at most 65536 bytes. Invalid input returns 400.

```json
{"items":[
  {"id":"b","instrumental":false,"energy":0.4,"loudnessLufs":-18},
  {"id":"a","instrumental":false,"energy":0.4,"loudnessLufs":-18},
  {"id":"c","instrumental":null,"energy":null,"loudnessLufs":null}
],"duplicates":[{"comparison":"exactFingerprint","ids":["a","b"]}]}
```

Items follow first occurrence order. Filter on strict true (instrumental) or false
(vocals) from `vocals.instrumental`. Missing measurements and unknown IDs give null.
Energy is `summary.energy`, the fraction above average loudness. Lower
`loudness.integrated` in LUFS means quieter. Suggestions require matching frame rates
and SHA-256 digests of complete fingerprint data (at least 256 frames). Both IDs
within groups and groups themselves sort lexically. These are candidates within this
request only. No approximate matching, file identity check or library changes.

## The music API (`/v2`) and the MCP server (`/mcp`)

The service is the music server's front door: beside `/v1`, on the same port, are:

- **Keys**: each integration its own, with scopes `read`, `play`, `library`,
  `get`, `admin`. Made on `/admin`, in either app's Settings → Server API, by
  `music-server keys create --name ... --scopes read,play`, or by an app linking with its
  music-server sign-in (`POST /v2/auth/app`, which also gives the service the sign-in it uses
  to act for its user, kept in `data/navidrome-auth.json`, readable by the service only).
  `Authorization: Bearer smk_...`, `X-Music-Key`, or `?key=` for addresses a player fetches.
- **The library**: search, artists, albums, songs, lyrics, streams and covers
  (byte ranges), likes, ratings, playlists, scans; every Subsonic method at
  `/v2/subsonic/<method>` by scope; Navidrome's own API at `/v2/navidrome/<path>` (admin).
- **Devices**: the apps link with `GET /v2/link` (an event stream, rpc down,
  frames and replies posted back), and each linked device is relayed at `/v2/devices/<id>/`
  with the paths it serves itself. `POST /v2/play`, `/v2/control`, `/v2/queue` act where
  music is playing now, else on the device used last.
- **History and stats**: every play, the apps' log and Navidrome's merged with
  the apps' 90-second rule; totals and top artists, albums and songs by period. Days
  begin at midnight Eastern, and the recaps go out at 8 in the morning there.
- **Events**: playback, likes, ratings, playlists, plays, albums added, scans,
  Soulseek requests, daily and weekly recaps, milestones. `GET /v2/events/stream` (server-sent
  events, `Last-Event-ID` resumes), `/v2/events/ws`, and webhooks signed with HMAC-SHA256
  (`X-Music-Signature`); `style: hermes` adds what Hermes's webhook adapter reads.
- **Soulseek** (`/v2/requests`), and everything `/v1` does under a key at `/v2/sonic/<path>`.
- **MCP**: 28 tools at `/mcp` (streamable HTTP, stateless), each a `/v2`
  call made with the caller's key. Anything that deletes refuses until called again with
  `confirm=true`, and says to ask the user first.

The reference is `/docs` (and `/openapi.json`); keys, webhooks and devices are on `/admin`.
It listens on the home network and Tailscale only: no tunnel points here.

## Beats at the ends

A beat-matched fade needs the right beats where one song ends and the next begins, which is where a tracker following the
whole song is weakest. After each analysis pass the worker (`music-analyse end-beats`) finds them again with the small
[beat_this](https://github.com/CPJKU/beat_this) network (Foscarin, Schlüter and Widmer, ISMIR 2024; code and weights under
the MIT licence), run on the first and the last 30 seconds, the most played tracks first. A track takes about 8 seconds on one core.

The image is built with the network: `beat-network/export.py` fetches the published weights, checks them and writes the
ONNX file the worker reads. `SONIC_BEAT_NETWORK` names another file; without one the apps use the whole track's beats.
The network also hears which beats start a bar, so a fade can land bar on bar.

## Running it

On the music server's host, from a copy of this directory at `~/sonic`, with the host's own
folders in `compose.override.yaml` and `SONIC_PATH_MAP` in `.env` beside it (see the top of
`compose.yaml`; neither file is in git). `artist-aliases.json` in `./data`, if there is one,
files an artist the library knows by two names under one (`{"Other Name": "Test Artist"}`).

```sh
docker compose up -d --build     # sonic and the library server; the model downloads into ./data on first start
docker logs -f sonic             # progress every couple of minutes
curl -s localhost:8650/v1/status
```

Settings are environment variables (`compose.yaml`): `SONIC_NAVIDROME_DB` (the library's
database), `SONIC_PATH_MAP` (the library's roots, as its database names them, to where the
files are mounted; the library server reads it too), `SONIC_WORKERS` (the worker's threads,
every core unless set), `SONIC_ANALYSER` (the worker's path), `SONIC_RESYNC_HOURS`,
`SONIC_PORT`, `SONIC_TOKEN`, `SONIC_ALSO_AT` (the machine's other addresses for the apps, found
by themselves when unset), `SONIC_OLLAMA` and `SONIC_TRANSLATE_MODEL` (lyric translations). The image builds the worker, the library server and the web
player from the repository's `rust/`, or the copy `SONIC_RUST` names in `.env`.

The web player (`rust/apps/music-web`) is the desktop app's pages and look in a browser, served
by the library server at `/app/` on its port (the server's own address opens it); it signs in
with a library account and plays through the browser. Each file is played as it is; one the
browser cannot decode (ALAC in most browsers) is converted to FLAC, which is lossless, never to
a lossy format. Covers are sent with a long cache lifetime, as Navidrome sent them: a cover's id
changes with its picture. `LIBRARY_WEB` names the folder it is
served from, the image's `/usr/local/share/music-web` unless set.

### Moving from Navidrome

The library server takes Navidrome's place once, from Navidrome's own data, with Navidrome
stopped so nothing changes during the copy; Navidrome's container and data are kept as they
were, to go back to.

```sh
docker compose build
docker stop navidrome
docker compose run --rm -v /path/to/navidrome/data:/navidrome:ro \
  -e LIBRARY_NAVIDROME_DB=/navidrome/navidrome.db library music-library copy
docker compose up -d
```

`copy` brings the database and the artwork Navidrome kept, and keeps the copy only when every
row of every table it checks is the same in both; it fails otherwise, and Navidrome can be
started again as it was.

A playlist's answer (`getPlaylist`) also carries `addedOrder`, its songs' ids in the order they were
added, which moving songs does not change. Songs from before the server kept this count as added in
the order the playlist had then. A smart playlist has none.

Every night at 03:00 (Eastern) serving makes a dated copy of the database in `library/backups`, and
beside it `playlists-*.json`, the playlists alone; a night missed while it was off is made up when
it starts. Fourteen of each are kept. To put one playlist back, by its name or id, and leave
everything else as it is:

```sh
docker exec music-library music-library restore /library/backups/playlists-20260101T080000Z.json "Mix"
```

It first saves the playlists as they are to `before-restore-*.json`, so that can be undone the same way.

The library server's settings: `LIBRARY_DATA` (its database, artwork, caches and backups), `LIBRARY_PORT`,
`LIBRARY_PATH_MAP` (`/music/music=/mnt/media/music,...`: the libraries' paths as the database keeps
them, to where the files are), `LIBRARY_WEB` (the built web player), `LIBRARY_SONIC_URL` (the sonic
service) and `LIBRARY_NAVIDROME_DB` (the database `copy` reads).

The library server's other commands, run the same way: `backup` makes both copies now, `scan [full]` brings the library up to date with its
folders (serving does every 15 minutes, and when a client asks; `full` reads every file again),
and `tags FILE` lists a file's tags as the scan reads them.

Checking it against Plex, once it has analysed some of the library:

```sh
docker compose exec sonic music-server compare-plex \
  --plex-db /plex/com.plexapp.plugins.library.db --analysis "/plex/Music Analysis 5" "/plex/Music Analysis 7" \
  --local-root /srv/media
```

(with Plex's `Databases` directory mounted read-only at `/plex`).

## The code

`rust/apps/music-server`, one module per subject above; its tests run with the workspace's
(`cargo test -p music-server`).
