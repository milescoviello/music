//! Prose from the server's metadata agents, without its markup.

use regex::Regex;

pub struct ServerText;

impl ServerText {
    /// Last.fm text ends with a "Read more on Last.fm" anchor. The prose is worth showing;
    /// the link and the tags are not. Nil for anything that is empty once they are gone.
    pub fn plain(html: Option<&str>) -> Option<String> {
        let mut text = html?.trim().to_string();
        if text.is_empty() {
            return None;
        }
        if let Some(anchor) = text.find("<a ") {
            text = text[..anchor].to_string();
        }
        static TAGS: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        let tags = TAGS.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
        text = tags.replace_all(&text, "").to_string();
        let text = text.trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ServerText;

    #[test]
    fn biographies_lose_their_read_more_link() {
        let raw = "The Lowlight Club is the project of Jo Marsh. <a href=\"https://www.last.fm/music/The+Lowlight+Club\">Read more on Last.fm</a>";
        assert_eq!(
            ServerText::plain(Some(raw)),
            Some("The Lowlight Club is the project of Jo Marsh.".to_string())
        );
        assert_eq!(ServerText::plain(Some("  ")), None);
        assert_eq!(ServerText::plain(Some("<a href=\"x\">Read more</a>")), None);
        assert_eq!(ServerText::plain(None), None);
    }
}