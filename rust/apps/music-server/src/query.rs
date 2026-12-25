use std::str::FromStr;

#[derive(Debug, Default, Clone)]
pub struct Query {
    pairs: Vec<(String, String)>,
}

impl Query {
    pub fn parse(raw: &str) -> Query {
        Query {
            pairs: form_urlencoded::parse(raw.as_bytes())
                .into_owned()
                .filter(|(_, value)| !value.is_empty())
                .collect(),
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self, name: &str) -> &str {
        self.get(name).unwrap_or("")
    }

    pub fn flag(&self, name: &str) -> bool {
        matches!(self.get(name), Some("1" | "true" | "yes"))
    }

    pub fn list(&self, name: &str) -> Vec<String> {
        self.text(name)
            .split(',')
            .filter(|item| !item.is_empty())
            .map(String::from)
            .collect()
    }

    pub fn number<T: FromStr>(&self, name: &str) -> Option<T> {
        self.get(name)?.trim().parse().ok()
    }

    pub fn between(&self, name: &str, default: i64, low: i64, high: i64) -> i64 {
        self.number(name).map_or(default, |value: i64| value.clamp(low, high))
    }

    pub fn count(&self, name: &str, default: usize, high: usize) -> usize {
        self.between(name, default as i64, 1, high as i64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_the_server_always_read_them() {
        let query = Query::parse("q=salt+%2B+cedar&limit=900&points=-3&bad=x&detail=1&empty=&ids=a,,b&q=second");
        assert_eq!(query.text("q"), "salt + cedar");
        assert_eq!(query.count("limit", 50, 500), 500);
        assert_eq!(query.between("points", 128, 0, 1000), 0);
        assert_eq!(query.between("bad", 7, 0, 10), 7);
        assert!(query.flag("detail") && !query.flag("empty"));
        assert_eq!(query.get("empty"), None);
        assert_eq!(query.list("ids"), ["a", "b"]);
    }
}
