//! Text by the columns it takes: titles in any script line up, and a long one is cut
//! with an ellipsis at a character, never in the middle of one.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// At most `columns` wide, an ellipsis where it was cut.
pub fn fit(text: &str, columns: usize) -> String {
    if width(text) <= columns {
        return text.to_string();
    }
    if columns == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w + 1 > columns {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Exactly `columns` wide: cut, or padded with spaces.
pub fn pad(text: &str, columns: usize) -> String {
    let fitted = fit(text, columns);
    let spare = columns.saturating_sub(width(&fitted));
    fitted + &" ".repeat(spare)
}

/// Right-aligned in `columns`.
pub fn right(text: &str, columns: usize) -> String {
    let fitted = fit(text, columns);
    " ".repeat(columns.saturating_sub(width(&fitted))) + &fitted
}

/// Words wrapped to `columns`, long words cut.
pub fn wrap(text: &str, columns: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if width(&candidate) <= columns {
                line = candidate;
            } else {
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                }
                line = fit(word, columns);
            }
        }
        lines.push(line);
    }
    lines
}

/// "3:41", "1:02:03".
pub fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    if total >= 3600 {
        format!("{}:{:02}:{:02}", total / 3600, total / 60 % 60, total % 60)
    } else {
        format!("{}:{:02}", total / 60, total % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_text_is_cut_by_columns() {
        assert_eq!(width("ab"), 2);
        assert_eq!(width("音楽"), 4);
        assert_eq!(fit("音楽が好き", 5), "音楽…");
        assert_eq!(width(&pad("音楽", 6)), 6);
        assert_eq!(right("7:46", 6), "  7:46");
        assert_eq!(fit("short", 10), "short");
    }

    #[test]
    fn wraps_and_clocks() {
        assert_eq!(wrap("one two three", 7), vec!["one two", "three"]);
        assert_eq!(clock(61.9), "1:01");
        assert_eq!(clock(3723.0), "1:02:03");
    }
}
