use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Value, json};

use crate::names::pattern;

const PATIENCE: Duration = Duration::from_secs(300);

static NUMBERED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*(\d+)[.):]\s*(.*)$"));

pub struct Model {
    agent: ureq::Agent,
    address: String,
    name: String,
}

/// Numbered lines rather than JSON: in Ollama's JSON mode the model can pad with white space until it
/// runs out of tokens, and ten lines took over ten minutes.
fn numbered(text: &str, count: usize) -> Option<Vec<String>> {
    let mut found: HashMap<usize, String> = HashMap::new();
    for line in text.lines() {
        if let Some(line) = NUMBERED.captures(line)
            && let Ok(number) = line[1].parse()
        {
            found.entry(number).or_insert_with(|| line[2].trim().to_string());
        }
    }
    (1..=count).map(|number| found.remove(&number)).collect()
}

impl Model {
    pub fn new(address: &str, name: &str) -> Model {
        let agent = ureq::Agent::config_builder().timeout_global(Some(PATIENCE)).build();
        Model {
            agent: agent.into(),
            address: format!("{}/api/chat", address.trim_end_matches('/')),
            name: name.into(),
        }
    }

    pub fn translate(&self, language: &str, lines: &[String]) -> Result<Vec<String>, String> {
        let count = lines.len();
        let listed: Vec<String> = (1..).zip(lines).map(|(at, line)| format!("{at}. {line}")).collect();
        let prompt = format!(
            "Translate these numbered song lyric lines ({language}) into natural English. Keep each line's meaning \
             and tone, and add nothing. A line already in English stays as it is. Answer with exactly {count} \
             numbered lines, in the same order, and nothing else.\n\n{}",
            listed.join("\n")
        );
        let body = json!({"model": self.name, "stream": false, "think": false, "keep_alive": "2m",
            "options": {"temperature": 0.2, "num_predict": 48 * count, "num_thread": 4},
            "messages": [{"role": "user", "content": prompt}]});
        let mut answer = self
            .agent
            .post(&self.address)
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| e.to_string())?;
        let text = answer.body_mut().read_to_vec().map_err(|e| e.to_string())?;
        let answer: Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
        numbered(answer["message"]["content"].as_str().unwrap_or(""), count)
            .ok_or_else(|| format!("the model did not answer with {count} lines"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_lines_are_read_in_order_or_not_at_all() {
        assert_eq!(
            numbered("1. I called\n2) your name\n", 2).unwrap(),
            ["I called", "your name"]
        );
        assert_eq!(
            numbered("Here you go:\n2: two\n1. one\n2. again\n3. three", 3).unwrap(),
            ["one", "two", "three"]
        );
        assert_eq!(numbered("1. one\n3. three", 3), None);
    }
}
