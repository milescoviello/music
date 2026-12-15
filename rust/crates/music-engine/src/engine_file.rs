//! The engine's calling card: where the control server listens and the token its local clients (the TUI, the tests)
//! present, written on start and removed on exit.
//!
//! `$XDG_RUNTIME_DIR/com.milescoviello.Music/engine.json`, mode 0600, or wherever
//! `MUSIC_APP_ENGINE` points (the tests, which give each copy its own). A client reads
//! it, connects to `port` with `Authorization: Bearer <token>`, and is a client of this
//! engine with no pairing. The file's presence and its `pid` are what a launcher could
//! check before starting a second player.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Contents {
    port: u16,
    token: String,
    pid: u32,
    headless: bool,
}

pub fn path() -> Option<PathBuf> {
    if let Some(chosen) = std::env::var_os("MUSIC_APP_ENGINE").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(chosen));
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|r| !r.is_empty())?;
    Some(Path::new(&runtime).join("com.milescoviello.Music").join("engine.json"))
}

/// Written after the server has listened: `port` is the one it took, which is not the
/// preferred one when that was taken by another engine.
pub fn write(port: u16, token: &str, headless: bool) -> std::io::Result<()> {
    let Some(url) = path() else { return Ok(()) };
    let contents = Contents {
        port,
        token: token.into(),
        pid: std::process::id(),
        headless,
    };
    let data = serde_json::to_vec(&contents).unwrap_or_default();
    if let Some(folder) = url.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Private from the moment it exists, then moved over: a crash part-way never leaves
    // half a file, or a readable one.
    let temporary = url.with_extension("json.new");
    std::fs::write(&temporary, &data)?;
    set_private(&temporary)?;
    std::fs::rename(&temporary, &url)?;
    Ok(())
}

pub fn remove() {
    if let Some(url) = path() {
        let _ = std::fs::remove_file(url);
    }
}

#[cfg(unix)]
fn set_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn set_private(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_lands_where_it_should_and_is_private() {
        let dir = std::env::temp_dir().join(format!("engine-file-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // Without MUSIC_APP_ENGINE: in the session's runtime directory.
        unsafe { std::env::remove_var("MUSIC_APP_ENGINE") };
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
        assert_eq!(path(), Some(dir.join("com.milescoviello.Music").join("engine.json")));
        let url = dir.join("engine.json");
        unsafe { std::env::set_var("MUSIC_APP_ENGINE", &url) };
        assert_eq!(path(), Some(url.clone()));

        write(47823, "tok", true).unwrap();
        assert!(url.exists());
        let text = std::fs::read_to_string(&url).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["port"], 47823);
        assert_eq!(value["token"], "tok");
        assert_eq!(value["pid"], std::process::id());
        assert_eq!(value["headless"], true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&url).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        remove();
        assert!(!url.exists());
        unsafe { std::env::remove_var("MUSIC_APP_ENGINE") };
    }
}
