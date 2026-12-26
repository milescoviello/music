# Skins

A skin is a text file, `name.sonicskin`: JSON that says what is drawn, what moves it and what a touch
does. The same file works on the phone and the desktop. The three that come with the apps are in
`rust/crates/music-pictures/skins`.

```json
{
  "name": "Plain",
  "by": "Test Maker",
  "colours": {"ink": "cover.light"},
  "behind": {"fills": [{"from": [0, 0], "to": [0, 1], "stops": [[0, "#4a4038"], [1, "#1d1815"]]}], "grain": [{"amount": 0.03, "along": 70}]},
  "parts": {
    "disc": [
      {"cover": [0, 0, 320, 320], "round": true, "turn": {"about": [160, 160], "by": "turned", "each": 200}},
      {"rings": {"centre": [160, 160], "from": 60, "to": 158, "every": 2}, "stroke": "#ffffff/0.06"}
    ]
  },
  "layouts": [
    {"size": [360, 560], "layers": [
      {"use": "disc", "at": [20, 20], "shadow": {"by": [0, 6], "blur": 10, "fill": "#000000/0.6"}},
      {"text": {"show": "title", "at": [20, 360], "width": 320, "size": 24, "font": "handwritten", "align": "centre"}, "fill": "ink"},
      {"wave": {"area": [20, 410, 320, 40], "count": 90, "centred": true, "played": "ink"}, "fill": "ink/0.3", "touch": {"seek": "across"}},
      {"circle": [180, 500, 30], "fill": "cover.accent", "inner": {"by": [0, 1], "blur": 1, "fill": "#ffffff/0.6"}, "touch": "play_pause"}
    ]}
  ]
}
```

`layouts` are arrangements for screens of different shapes: the one nearest the screen's is drawn, as large as
fits, in the units of its own `size`. A skin with one arrangement may have `size` and `layers` at the top instead.
Later layers lie over earlier ones. `parts` are layers used in more than one place.

`behind` fills the whole screen, whatever its shape: `fills` are laid over each other, their gradients going from
0 to 1 across the screen and down it, and `grain` roughens them.

## What a layer is

Each layer has one of these:

| Key | Value |
|---|---|
| `rect` | `[x, y, width, height]`, with `radius` for round corners |
| `circle` | `[x, y, radius]` |
| `path` | SVG's `M L H V Q C Z`, large or small; `"even_odd": true` cuts holes |
| `rings` | circles inside each other: `centre`, `from`, `to`, `every` |
| `cover` | `[x, y, width, height]`; `"round": true` cuts it to a circle, `"spun": degrees` smears it round as if it turned |
| `text` | `show` (`title`, `artist`, `album`, `elapsed`, `left`, `duration`, `format` or `{"always": "VU"}`), `at`, `width`, `size`, `bold`, `align` (`left`, `centre`, `right`), `spacing`, `capitals` and `font` |
| `bars` | the spectrum: `area`, `count` (to 64), `gap`, and `steps` for lamps in place of whole bars |
| `wave` | the song's loudness from start to end: `area`, `count` (to 256), `gap`, `centred`, and `played`, the fill of what has been heard |
| `layers` | a group, which moves as one |
| `use` | a part, by its name |

`at` moves a layer and `scale` resizes it. `font` is `plain` (the app's own), `handwritten`, `engraved`, `typed` or
`segments`; words with a letter a font lacks are written in the app's own.

## Colours

`fill` and `stroke` (with `line`, its width) take:

- `"#rrggbb"`, or `"#rrggbbaa"`;
- `"cover.accent"`, `"cover.ink"` (the accent, dark enough for paper), `"cover.light"`, `"cover.dark"` or
  `"cover.darker"`, from the cover playing;
- a name from `colours`;
- any of these thinned: `"#ffffff/0.4"`;
- a gradient: `{"from": [x, y], "to": [x, y], "stops": [[0, "..."], [1, "..."]]}`,
  `{"centre": [x, y], "radius": r, "stops": [...]}`, or round a point, as light on turned metal,
  `{"centre": [x, y], "start": degrees, "sweep": [...]}`.

## Material

| Key | Value |
|---|---|
| `shadow` | `by: [x, y]`, `blur` and `fill`, thrown on what lies under the layer |
| `inner` | the same, thrown on the layer by its own edge: dark for something sunk in, light for a lit edge |
| `blur` | how far the layer itself is blurred |
| `grain` | `amount`; `along` draws it out sideways, as brushed metal, and `thick` widens the streaks, as wood |

## Movement

`by` names what moves it: `level` (the loudness), `level_left` and `level_right` (0.71 is 0 VU), `position` (0 to 1
through the song), `elapsed` (seconds), `turned` (seconds the machine has run), `playing` (0 to 1, easing as it
starts and stops) or `volume`.

| Key | Value |
|---|---|
| `turn` | `about`, `by`, and `to: [degrees, degrees]`, or `each: degrees` for every one of `by` |
| `shift` | `by` and `to: [[x, y], [x, y]]` |
| `grow` | `about`, `by`, `to: [scale, scale]` |
| `stretch` | the same, across only |
| `opacity` | a number, or `by` and `to` |
| `when` | `playing`, `paused`, `shuffled`, `unshuffled`, `repeating` or `unrepeating`: shown only then |

`from: [low, high]` narrows what part of `by` counts.

## Touch

`touch` is `play_pause`, `play`, `pause`, `next`, `previous`, `shuffle`, `repeat`, `queue`, `lyrics`, `menu`, `output`
or `close`; such a layer gives way a little under a finger, and does its work when let go. Or it is
`{"seek": how}` or `{"volume": how}`, where `how` is `across` for a bar touched anywhere, `turn` for a layer dragged
round by its own `turn`, and `shift` for one dragged along its own `shift`.

On the phone a skin takes the whole screen, so its tall layout needs `menu`, `output` and a way to `close`.

## Classic mode

Classic mode reads Winamp 2's skins as they are: a `.wsz`, a zip of `main.bmp` and the other sheets, with
`viscolor.txt` and `pledit.txt`. A sheet a skin leaves out is taken from the plain skin that comes with the apps.
The balance slider and the playlist's Add, Rem, Sel, Misc and List buttons are drawn and do nothing.
