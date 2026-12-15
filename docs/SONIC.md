# Sonic analysis — how Plex does it, and ours

Plexamp's "sonic" features — Sonically Similar tracks, albums and artists, Sonic
Adventure, the sonic Guest DJs, track radio — all stand on one thing the Plex server
computes per track. This is what it is, found by taking Plex Media Server 1.4x apart on
the music server's host (working files kept outside this repo), and
how `server/sonic` rebuilds it.

## The sonic vector

- **Model:** `Plex Media Server/Resources/Music.tflite` (3.1 MB). Input `model/Placeholder`
  `[1, 187, 96]` float32, output `model/Sigmoid` `[1, 50]`. Those are the tensor names
  and shapes of the open MusiCNN tagger: 187 frames × 96 mel bands is three seconds of
  16 kHz audio, and the 50 outputs are tag probabilities. It is a TFLite conversion of
  Essentia's public **msd-musicnn-1** (Million Song Dataset tags): a third of its 1-D
  weight tensors appear byte for byte in that model's graph and none in the MagnaTagATune
  one, and the public model through the same recipe reproduces Plex's stored vectors.
- **Input features:** Essentia's `TensorflowInputMusiCNN` — 512-sample frames, 256 hop,
  Hann, power spectrum, 96 Slaney mel bands to 8 kHz with unit-triangle normalisation,
  `log10(1 + 10000·x)`. Plex links Essentia: its binary carries the algorithm and
  parameter names (`MelBands`, `slaneyMel`, `lowMelFrequencyBound`…).
- **Audio:** decoded mono and resampled to 16 kHz with Essentia's best-quality resampler.
- **Per track:** the model on back-to-back (non-overlapping) 187-frame windows from the
  start, the last partial window dropped, and the 50 outputs averaged.
- **Verified:** that recipe reproduces the vectors Plex stored at cosine similarity
  0.99987 and 0.99900 on the two tracks checked. (With Essentia's default "medium"
  resampler it is 0.994–0.999; the resampler was the difference.)

Checked again once the service had analysed its first 252 tracks, against every vector
Plex stored for the same files (`python -m sonic compare-plex`): cosine mean 0.99962,
median 0.99977, 5th percentile 0.99872, worst 0.99647; and the ten nearest neighbours
of each track agree with Plex's 92.6 % of the time.

## Where Plex keeps them

`Plug-in Support/Databases/Music Analysis <section>/`:

- `Track.tree`, `Album.tree`, `Artist.tree` — Spotify Annoy indexes, **angular** metric,
  **f = 50**: 212-byte nodes of `int32 n_descendants`, a 4-byte union (`children[0]`, or
  for items the vector's squared norm), `int32 children[1]`, then 50 float32. The first
  *n* nodes are the items; split nodes follow, roots last.
- `Mapping.db` — SQLite `mappings(id, external_id, metadata_type)`: Plex metadata id ↔
  tree item index, for tracks (10), albums (9) and artists (8).
- Each analysed track's `extra_data` carries `ms:musicAnalysisVersion=1`.

Neighbours are cosine distance in that space; Plexamp's DJ Gemini, for example, asks for
the ten nearest with `maxDistance=0.175`.

## The seekbar's shape

Plexamp asks the server for `/library/streams/<audio stream>/levels?subsample=128`.
Unsubsampled, that is **BS.1770 momentary loudness every 100 ms** (1,935 readings for a
193.5 s track), floored near −40 LUFS; subsampled, 128 readings that are close to
per-bucket means in dB (within about 0.5 dB — Plex's exact filter was not pinned down,
and at 35 points tall it does not show).

Plexamp turns those into bar heights in its player (`ProcessLoudnessData`): floor −35,
scale to 0–100, square for contrast (×1.5/100), normalise to 90/2.2, `x^1.2 / 2.4`, and
scale so the loudest is 35 points; then linear interpolation to 128 points. That transform
is `SeekbarShape` in `App/Core/SonicClient.swift`, tested.

The app asks our service for `/levels?points=128` for the track playing and the two
behind it (`SeekbarLevelsStore`, `App/Core/SeekbarLevels.swift`), keeps the answers in
memory and in `Caches/Music/Levels`, and for a track the service has not analysed falls
back to the same readings measured from the file once it is on the phone
(`TrackShape.levels`): BS.1770 momentary every 100 ms over the whole track, floored at
−40, averaged in dB over spans `i·n/128 ..< (i+1)·n/128`, rounded to 0.1 dB — the
service buckets identically, so the two sources draw the same.

The same stream also carries Plex's loudness analysis — `ld:gain`, `ld:loudness`,
`ld:lra`, `ld:peak`, and `ld:startRamp` / `ld:endRamp` as `"<loudness> <seconds>;…"`
pairs, which is what Sweet Fades sizes its overlaps from.

## Ours: `server/sonic`

A service on the music server's host that does the above for every track Navidrome has, keyed by Navidrome's
song, album and artist ids, and serves it to the app on port 8650:

| Endpoint | Plexamp feature |
|---|---|
| `GET /v1/status` | analysed counts |
| `GET /v1/tracks/{id}/levels?points=128` | seekbar shape |
| `GET /v1/tracks/{id}/similar?limit=&exclude_artist=` | Sonically Similar, DJ Gemini, DJ Freeze |
| `GET /v1/tracks/{id}/distant?limit=` | Outside Your Comfort Zone |
| `GET /v1/albums/{id}/similar`, `GET /v1/artists/{id}/similar` | Sonically Similar Albums / Artists |
| `GET /v1/path?from=&to=&steps=` | Sonic Adventure, DJ Stretch |
| `GET /v1/radio?seed=&exclude=&limit=` | track radio, stations |

Beyond Plex, the same pass measures each track's beats, tempo and key
(`/v1/tracks/{id}/rhythm`), for beat-matched crossfades, and serves the model's 50 tags
(`/v1/tracks/{id}/tags`, `/v1/tags/{tag}/tracks`) — the source of the app's mood
stations. Plex's model is MSD MusiCNN, so its outputs are the Million Song Dataset's
Last.fm tags: rock, pop, chill, sad, happy, party, 80s and the rest.

## Ours, in Rust

The analysis is now our own (`rust/crates/music-analysis`), run on the server by the
`music-analyse` worker. One decode per file feeds the BS.1770 meter at the file's own rate,
a 22.05 kHz mono Fourier transform for tempo, beats, key, chords, sections, the spectrogram
and the fingerprint, and the network's 16 kHz frontend.

The network and its frontend are the recipe above, through tract from Essentia's ONNX
export. The 16 kHz signal comes from a large-block FFT resampler that passes the band
almost to 8 kHz, then a short linear-phase filter (`band_edge.rs`) rolls it off from 94%
of the band, as Essentia's resampler did, so the vectors stay comparable with the ones
stored before. Against the earlier Python results for 48 tracks across 44.1, 48 and
96 kHz files: vector cosine 0.9999 on average (worst 0.9994), levels within 0.08 dB on
average and aligned on every track, integrated loudness within 0.06 LU on average. Tempo
agreed on 35 of the 48 (the rest at double, half or one and a half), key on 24 (12 more
the relative key or a fifth away).

Version 4 puts the beat confidence on the stored scale. Its steadiness is measured on the
refined beats, with the frame grid's half frame of spread left out, so a perfectly even
beat reads as steady at any tempo. The raw measure is then matched to the old tracker's
quantile for quantile: 800 tracks drawn at random against the stored values of all 24,271.
Raw, 88% of tracks reached the beat-matched fade line of 1.5 against the old 72%;
calibrated, 71%, with the median where it was. The two trackers make the same call on 77%
of the tracks, as they rank tracks differently. Neighbouring sections that fall in one
group are one section, so a part cut in two no longer counts as heard twice when the
sections are named. The length the audio decodes to is kept apart from the length the
library gives (`heard` and `duration`), and `/v1/tracks/short` lists the files whose audio
ends more than 5 s and 5% early. A track the analyser failed on is tried again when the
version moves on, as an older analysis is.

Lists answer `{"items": [{"id": "...", "distance": 0.12}]}`; levels answer
`{"id": "...", "hop": 0.1, "levels": [-39.9, ...]}`. A track not analysed yet is a 404,
which the app treats as "fall back to Navidrome's similar songs".

### The instrumental filter

The analysis says how much of a track has a voice and whether it is mostly without one.
The server keeps both with the track and answers the ids of the instrumental ones at
`/v1/tracks/voices`; the engine asks for them every six hours while a filter is chosen
(Settings: Voices, Any, Instrumental Only or With Vocals Only) and keeps Autoplay's picks
(an album stays whole), stations, mixes and their extensions, search and the track lists
to it. A track the server has not analysed counts as sung. With no list from the server,
nothing is left out, and the log says so.

### Copies of one recording

After each analysis pass the server asks the worker (`music-analyse duplicates`) which
tracks are copies of one recording: tracks within three seconds of each other in length
whose fingerprints agree on at least 85% of their bits at their best alignment, screened on
their first twelve seconds first. The whole library of 24,163 fingerprints took 25 s and
490 MB, and found 625 recordings held more than once (1,284 tracks). `/v1/tracks/duplicates`
serves the groups with each copy's title and artist. The apps count a group as one song in
the history's counts and charts (stats, Most Played, the play log): copies tagged alike
were one already, and now copies tagged differently are too. Nothing is merged on the
server or in the files.

### More like this

`/v1/tracks/{id}/alike` takes the 60 tracks nearest in sound and puts them in order with
the tempo and the key: one within 4% in tempo (or at double or half) and one in a key that
mixes with this one's on the Camelot wheel (the same code, a step either way, or the
relative key) each count as 0.04 off the distance. Each track says why it is there. Both
players list twelve under the Analysis page. The same rule marks Up Next: a song whose key does not mix with
the one before it gets a small warning, from keys the engine asks for a hundred songs at a
time (`POST /v1/tracks/analysis` now gives each one's key and tempo).

### In the players

Both apps fetch the playing song's document (`GET /v1/tracks/{id}/analysis?detail=1`) through the
engine (`TrackAnalyses`), once per track while the app runs; a 404 is asked again after
ten minutes. With `detail=1` the server sends the spectrogram in detail in place of the
pass's coarse one (48 bands, 4 columns a second): `music-analyse detail` reads the file at
its own rate into 192 bands evenly spaced in pitch from 30 Hz to 16 kHz, 24 columns a
second (fewer past half an hour), over the 90 dB under the track's loudest. Each band is
read at the shortest of three windows (about 23, 93 and 370 ms) whose bins are no wider
than the band, so bass notes a tone apart stay apart and a brief hit in the treble is not
missed; the short window is averaged over several frames a column, and power is per hertz
so the three meet without a step. It is made the
first time a player asks, in about a second, and kept compressed under `spectrograms/`
(3 GB, the one read longest ago going first). The last copy of each document is kept on
disk per server (`AnalysisStore`, 400 MB, the oldest going first) and shown, marked as
such, when the server cannot be reached. When the server has not analysed the song playing,
the app analyses it itself without the network (so no similarity, tags or voice): the
desktop from a file or the stream, the phone only from a copy it holds and not while it is
hot or in Low Power Mode. That analysis is kept apart from the server's copies and shown,
marked as made on the device, until the server's comes. The player's Analysis page beside the
lyrics draws the spectrogram with the sections, beats, bars and chords under the
playhead, lists the figures (worded once, in `music_core::analysis::facts`, for both
apps), and lists the sections; a tap on either moves the song there. The server adds the
library around the track when it serves the document (`library`): the Loudness figures say
how far the track is from the library's average loudness, flagging one 6 LU or more below
it, and a Recording group gives the fingerprint and the track's other copies of its
recording, with their albums and formats. A song's Stats page charts its energy over the
song. The timeline zooms
(a pinch, or Ctrl with the scroll wheel on the desktop, or its buttons) and scrolls
sideways, with a time axis whose step follows the zoom and the spectrogram's frequencies
marked at its left edge. The seek bar shows the sections as one thin line whose colours
blend at the joins, dim ahead of the playhead: on the phone always, on the desktop while the
player is in Analysis mode.
