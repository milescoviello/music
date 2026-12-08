//! mcli: the Music app in a terminal. The desktop app's engine is the player; this is its
//! second face, the window its first: either runs alone, or both at once on one queue.

mod cli;
mod engine;
mod term;
mod text;
mod tui;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    args.retain(|a| a != "--json");
    if let Err(failure) = cli::run(args, json) {
        eprintln!("mcli: {failure}");
        std::process::exit(1);
    }
}
