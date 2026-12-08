import Foundation

/// The engine's calling card: where the control server listens and the token its local
/// clients (the TUI, the tests) present, written on start and removed on exit.
///
/// `$XDG_RUNTIME_DIR/com.milescoviello.Music/engine.json`, mode 0600, or wherever
/// `MUSIC_APP_ENGINE` points (the tests, which give each copy its own). A client reads
/// it, connects to `port` with `Authorization: Bearer <token>`, and is a client of this
/// engine with no pairing. The file's presence and its `pid` are what a launcher could
/// check before starting a second player.
enum EngineFile {
    private struct Contents: Codable {
        var port: UInt16
        var token: String
        var pid: Int32
        var headless: Bool
    }

    static func path() -> URL? {
        let override = ProcessInfo.processInfo.environment["MUSIC_APP_ENGINE"]
        if let override, !override.isEmpty {
            return URL(fileURLWithPath: override)
        }
        guard let runtime = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"], !runtime.isEmpty else { return nil }
        return URL(fileURLWithPath: runtime).appendingPathComponent("com.milescoviello.Music/engine.json")
    }

    /// Written after the server has listened: `port` is the one it took, which is not
    /// the preferred one when that was taken by another engine.
    static func write(port: UInt16, token: String, headless: Bool) {
        guard let url = path() else { return }
        let contents = Contents(port: port, token: token, pid: ProcessInfo.processInfo.processIdentifier, headless: headless)
        guard let data = try? JSONEncoder().encode(contents) else { return }
        let folder = url.deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try data.write(to: url, options: .atomic)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        } catch {
            FileHandle.standardError.write(Data("engine.json: \(error)\n".utf8))
        }
    }

    static func remove() {
        guard let url = path() else { return }
        try? FileManager.default.removeItem(at: url)
    }
}