//! Loads a downloads catalog, writes it back in memory, and reports any difference: proof the
//! Rust app keeps every field the Swift app wrote. Prints counts and key names only.
//! `cargo run --example catalog_check -- path/to/catalog.json`
use music_core::download_catalog::DownloadCatalog;

fn diff(path: &str, a: &serde_json::Value, b: &serde_json::Value, out: &mut Vec<String>) {
    match (a, b) {
        (serde_json::Value::Object(x), serde_json::Value::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    Some(w) => diff(&format!("{path}.{k}"), v, w, out),
                    None => out.push(format!("lost key {}", generic(path, k))),
                }
            }
            for k in y.keys() {
                if !x.contains_key(k) {
                    out.push(format!("added key {}", generic(path, k)));
                }
            }
        }
        (serde_json::Value::Array(x), serde_json::Value::Array(y)) => {
            if x.len() != y.len() {
                out.push(format!("array length changed at {}", generic(path, "")));
            }
            for (v, w) in x.iter().zip(y) {
                diff(path, v, w, out);
            }
        }
        (serde_json::Value::Number(x), serde_json::Value::Number(y)) => {
            if (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() > 1e-9 {
                out.push(format!("number changed at {}", generic(path, "")));
            }
        }
        _ => {
            if a != b {
                out.push(format!("value changed at {}", generic(path, "")));
            }
        }
    }
}

/// The path with ids taken out, so nothing of the library is printed.
fn generic(path: &str, key: &str) -> String {
    let parts: Vec<&str> = path.split('.').collect();
    let mut out = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        if i >= 1 && (parts.get(i - 1) == Some(&"entries") || parts.get(i - 1) == Some(&"pending")) {
            out.push("<id>");
        } else {
            out.push(p);
        }
    }
    format!("{}.{key}", out.join("."))
}

fn main() {
    let path = std::env::args().nth(1).expect("a catalog path");
    let text = std::fs::read_to_string(&path).expect("readable");
    let original: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let catalog: DownloadCatalog = serde_json::from_str(&text).expect("decodes as a DownloadCatalog");
    let again = serde_json::to_value(&catalog).unwrap();
    let mut out = Vec::new();
    diff("", &original, &again, &mut out);
    out.sort();
    out.dedup();
    println!(
        "{} entries, {} pending, {} kinds of difference",
        catalog.entries.len(),
        catalog.pending.len(),
        out.len()
    );
    for line in out.iter().take(30) {
        println!("  {line}");
    }
}
