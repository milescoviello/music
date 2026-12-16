//! The icons, drawn here on a 16-unit grid in the text colour, after the desktop's symbolic ones.

const PATHS: &[(&str, &str)] = &[
    (
        "search",
        "M7 2a5 5 0 1 0 3 9l3 3 1-1-3-3a5 5 0 0 0-4-8zm0 1.5a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7z",
    ),
    ("home", "M8 1.5 1 7.5h2V14h3.5v-4h3v4H13V7.5h2z"),
    (
        "settings",
        "M7 1h2l.4 1.9 1.3.6 1.7-1 1.4 1.4-1 1.7.6 1.3L15 7v2l-1.9.4-.6 1.3 1 1.7-1.4 1.4-1.7-1-1.3.6L9 15H7l-.4-1.9-1.3-.6-1.7 1-1.4-1.4 1-1.7-.6-1.3L1 9V7l1.9-.4.6-1.3-1-1.7 1.4-1.4 1.7 1 1.3-.6zm1 4.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z",
    ),
    (
        "artist",
        "M8 1a2.5 2.5 0 0 0-2.5 2.5v4a2.5 2.5 0 0 0 5 0v-4A2.5 2.5 0 0 0 8 1zM3.5 7a4.5 4.5 0 0 0 3.75 4.43V13.5H5V15h6v-1.5H8.75v-2.07A4.5 4.5 0 0 0 12.5 7H11a3 3 0 0 1-6 0z",
    ),
    (
        "album",
        "M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zm0 5a2 2 0 1 1 0 4 2 2 0 0 1 0-4zm0 1.25a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5z",
    ),
    ("compilation", "M2 3h5v10H2zm7 0h5v10H9z"),
    ("soundtrack", "M1 4h10v8H1zm11 2 3-2v8l-3-2z"),
    (
        "track",
        "M12 1v9.5a2.5 2.5 0 1 1-1.5-2.3V3.6L6 4.7v7.8a2.5 2.5 0 1 1-1.5-2.3V3.5z",
    ),
    ("heart", "M8 14 2.4 8.6A3.5 3.5 0 0 1 8 4a3.5 3.5 0 0 1 5.6 4.6z"),
    (
        "heart-outline",
        "M8 14 2.4 8.6A3.5 3.5 0 0 1 8 4a3.5 3.5 0 0 1 5.6 4.6zm0-2.1 4.5-4.4A2 2 0 0 0 9.6 5L8 6.6 6.4 5a2 2 0 0 0-2.9 2.5z",
    ),
    (
        "playlist",
        "M1 3h10v1.5H1zm0 3.5h10V8H1zM1 10h6v1.5H1zm9.5 0V7l4 2.5-4 2.5z",
    ),
    ("grid", "M2 2h5v5H2zm7 0h5v5H9zM2 9h5v5H2zm7 0h5v5H9z"),
    (
        "mood",
        "M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zM5.5 5a1 1 0 1 1 0 2 1 1 0 0 1 0-2zm5 0a1 1 0 1 1 0 2 1 1 0 0 1 0-2zM4.5 9h7a3.5 3.5 0 0 1-7 0z",
    ),
    ("label", "M1 2h6l8 8-5 5-8-8zm3 2a1 1 0 1 0 0 2 1 1 0 0 0 0-2z"),
    ("live", "M3 3h10v6H3zm-1 7h12v1.5H2zM6 13h4v1.5H6z"),
    (
        "single",
        "M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zm0 2.5a4.5 4.5 0 1 1 0 9 4.5 4.5 0 0 1 0-9zM8 7a1 1 0 1 0 0 2 1 1 0 0 0 0-2z",
    ),
    (
        "station",
        "M8 9a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM4.1 7.6a5.5 5.5 0 0 1 7.8 0l-1 1a4 4 0 0 0-5.8 0zM1.7 5.2a9 9 0 0 1 12.6 0l-1 1a7.5 7.5 0 0 0-10.6 0z",
    ),
    ("folder", "M1 3h5l1.5 1.5H15V13H1z"),
    ("chart", "M2 13h12v1.5H2zM3 8h2v4H3zm4-5h2v9H7zm4 3h2v6h-2z"),
    (
        "stats",
        "M2 2h12v12H2zm1.5 1.5v9h9v-9zM5 10h1.5v1.5H5zm2.25-3h1.5v4.5h-1.5zM9.5 5H11v6.5H9.5z",
    ),
    (
        "star",
        "m8 1 2.1 4.5 4.9.6-3.6 3.4.9 4.9L8 12l-4.3 2.4.9-4.9L1 6.1l4.9-.6z",
    ),
    ("rank", "M2 3h12v1.5H2zm2 3.5h8V8H4zM6 10h4v1.5H6z"),
    ("play", "M4 2.5v11l9-5.5z"),
    ("pause", "M3.5 2.5h3v11h-3zm6 0h3v11h-3z"),
    ("next", "M2.5 2.5v11L10 8zm8 0h2v11h-2z"),
    ("previous", "M13.5 2.5v11L6 8zm-8 0h-2v11h2z"),
    (
        "shuffle",
        "M11 2l3 2.5L11 7V5.5H9.5L4 12H1.5v-1.5h1.8L8.8 4H11zm0 7 3 2.5-3 2.5v-1.5H8.8L7.2 10.6l1-1.1 1.3 1.5H11zM1.5 4H4l2 2.4-1 1.1L3.3 5.5H1.5z",
    ),
    ("repeat", "M3 4h8V2l3 3-3 3V5.5H4.5V8H3zm10 4v4H5v2l-3-3 3-3v1.5h6.5V8z"),
    (
        "repeat-one",
        "M3 4h8V2l3 3-3 3V5.5H4.5V8H3zm10 4v4H5v2l-3-3 3-3v1.5h6.5V8zM7.5 7H9v4H7.5z",
    ),
    (
        "volume",
        "M1 5.5h3L8 2v12l-4-3.5H1zm9.5-1a4.5 4.5 0 0 1 0 7l-1-1a3 3 0 0 0 0-5zm1.8-2a7 7 0 0 1 0 11l-1-1a5.5 5.5 0 0 0 0-9z",
    ),
    ("lyrics", "M2 2h12v9H6l-4 3zm2.5 3v1.5h7V5zm0 2.5V9h5V7.5z"),
    ("queue", "M1 3h10v1.5H1zm0 3.5h10V8H1zM1 10h7v1.5H1zm9 0h5v1.5h-5z"),
    ("back", "M10.5 2 4.5 8l6 6 1-1-5-5 5-5z"),
    ("forward", "M5.5 2l6 6-6 6-1-1 5-5-5-5z"),
    ("down", "M2 5.5l6 6 6-6-1-1-5 5-5-5z"),
    (
        "more",
        "M3 6.5a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3zm5 0a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3zm5 0a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3z",
    ),
];

/// The icon's SVG, or an empty square for a name not drawn here.
pub fn svg(name: &str) -> String {
    let path = PATHS.iter().find(|(n, _)| *n == name).map_or("", |(_, path)| path);
    format!("<svg viewBox=\"0 0 16 16\" width=\"16\" height=\"16\" fill=\"currentColor\"><path d=\"{path}\"/></svg>")
}
