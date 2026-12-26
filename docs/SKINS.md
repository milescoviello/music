# Skins

A skin is a text file, `name.sonicskin`: JSON that says what is drawn, what moves it and what a touch
does. The same file works on the phone and the desktop. The three that come with the apps are in
`rust/crates/music-pictures/skins`.

```json
{
  "name": "Plain",
  "by": "Test Maker",
  "size": [360, 560],
  "colours": {"ink": "cover.light"},
  "layers": [
    {"cover": [20, 20, 320, 320], "round": true, "turn": {"about": [180, 180], "by": "turned", "each": 200}},
    {"text": {"show": "title", "at": [20, 370], "width": 320, "size": 21, "bold": true, "align": "centre"}, "fill": "ink"},
    {"rect": [20, 440, 320, 4], "radius": 2, "fill": "#ffffff/0.3", "touch": {"seek": "across"}},
    {"circle": [180, 500, 30], "fill": "cover.accent", "touch": "play_pause"}
  ]
}
```

`size` is the skin's own units; it is drawn as large as fits. Later layers lie over earlier ones.

## What a layer is

Each layer has one of these:

| Key | Value |
|---|---|
| `rect` | `[x, y, width, height]`, with `radius` for round corners |
| `circle` | `[x, y, radius]` |
| `path` | SVG's `M L H V Q C Z`, large or small |
| `cover` | `[x, y, width, height]`; `"round": true` cuts it to a circle |
| `text` | `show` (`title`, `artist`, `album`, `elapsed`, `left`, `duration` or `{"always": "VU"}`), `at`, `width`, `size`, `bold`, `align` (`left`, `centre`, `right`) |
| `bars` | the spectrum: `area`, `count` (to 64), `gap`, and `steps` for lamps in place of whole bars |
| `layers` | a group, which moves as one |

## Colours

`fill` and `stroke` (with `line`, its width) take:

- `"#rrggbb"`, or `"#rrggbbaa"`;
- `"cover.accent"`, `"cover.light"`, `"cover.dark"` or `"cover.darker"`, from the cover playing;
- a name from `colours`;
- any of these thinned: `"#ffffff/0.4"`;
- a gradient: `{"from": [x, y], "to": [x, y], "stops": [[0, "..."], [1, "..."]]}` or
  `{"centre": [x, y], "radius": r, "stops": [...]}`.

## Movement

`by` names what moves it: `level` (the loudness), `position` (0 to 1 through the song), `elapsed` (seconds),
`turned` (seconds the machine has run), `playing` (0 to 1, easing as it starts and stops) or `volume`.

| Key | Value |
|---|---|
| `turn` | `about`, `by`, and `to: [degrees, degrees]`, or `each: degrees` for every one of `by` |
| `shift` | `by` and `to: [[x, y], [x, y]]` |
| `grow` | `about`, `by`, `to: [scale, scale]` |
| `stretch` | the same, across only |
| `opacity` | a number, or `by` and `to` |
| `when` | `playing` or `paused`: shown only then |

`from: [low, high]` narrows what part of `by` counts.

## Touch

`touch` is `play_pause`, `play`, `pause`, `next`, `previous`, `shuffle` or `repeat`; or `{"seek": how}` or
`{"volume": how}`, where `how` is `across` for a bar touched anywhere, `turn` for a layer dragged round by its
own `turn`, and `shift` for one dragged along its own `shift`.

## Classic mode

Classic mode reads Winamp 2's skins as they are: a `.wsz`, a zip of `main.bmp` and the other sheets, with
`viscolor.txt` and `pledit.txt`. A sheet a skin leaves out is taken from the plain skin that comes with the apps.
The balance slider and the playlist's Add, Rem, Sel, Misc and List buttons are drawn and do nothing.
