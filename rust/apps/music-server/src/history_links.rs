use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Links {
    #[serde(default)]
    links: BTreeMap<String, Value>,
}

pub fn read(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = std::fs::read(path) else {
        return BTreeMap::new();
    };
    match serde_json::from_slice::<Links>(&text) {
        Ok(kept) => kept
            .links
            .into_iter()
            .filter_map(|(old, link)| Some((old, link["to"].as_str()?.to_string())))
            .filter(|(old, new)| old != new)
            .collect(),
        Err(error) => {
            eprintln!("music-server: {} is not readable: {error}", path.display());
            BTreeMap::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_links_to_another_song_are_given() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history-links.json");
        assert!(read(&path).is_empty());
        std::fs::write(
            &path,
            r#"{"links": {"old": {"to": "new", "why": "a single"}, "same": {"to": "same"}, "bad": 3, "none": {}}}"#,
        )
        .unwrap();
        assert_eq!(read(&path), BTreeMap::from([("old".into(), "new".into())]));
        std::fs::write(&path, "{").unwrap();
        assert!(read(&path).is_empty());
    }
}
