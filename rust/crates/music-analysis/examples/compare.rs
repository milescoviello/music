//! The analysis of each file given, as one JSON line, for checking against stored results:
//!
//!     cargo run --release --example compare -- MODEL.onnx FILE...
//!
//! Each line has the document, the similarity vector and the seconds the analysis took.

use std::path::Path;
use std::time::Instant;

use music_analysis::Model;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(model_path) = args.get(1) else {
        eprintln!("usage: compare MODEL.onnx FILE...");
        std::process::exit(2);
    };
    let network = match Model::load(Path::new(model_path)) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    for path in &args[2..] {
        let began = Instant::now();
        let outcome = music_analysis::analyse_file(Path::new(path), Some(&network));
        let seconds = began.elapsed().as_secs_f64();
        let line = match outcome {
            Ok(o) => serde_json::json!({
                "path": path,
                "seconds": seconds,
                "vector": o.vector,
                "analysis": o.analysis,
            }),
            Err(e) => serde_json::json!({ "path": path, "seconds": seconds, "error": e.to_string() }),
        };
        println!("{line}");
    }
}
