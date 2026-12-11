import Foundation
import Observation

/// Which of the server's music folders the UI is currently browsing.
///
/// `.all` is expressed by *omitting* `musicFolderId` from the request. Subsonic
/// treats an absent folder id as "every folder", so there is no fan-out, no merge
/// and no de-duplication to write -- the whole feature is one optional query
/// parameter threaded through the client.
enum LibraryScope: Hashable, Sendable {
    case all
    case folder(id: Int, name: String)

    var folderID: Int? {
        if case let .folder(id, _) = self { return id }
        return nil
    }

    /// `nil` means "do not send the parameter", i.e. all folders.
    var queryValue: String? {
        folderID.map(String.init)
    }

    /// As a log line says it, so a report shows which library a mix was built from.
    var logName: String {
        switch self {
        case .all: return "both libraries"
        case let .folder(id, name): return name.isEmpty ? "library \(id)" : name
        }
    }

    var shortName: String {
        if case let .folder(_, name) = self { return name }
        return "All"
    }

    /// Part of a cache filename, so every cached list is scoped to the folder it came
    /// from. Defined once here because six screens need it and a per-screen version
    /// would eventually disagree with itself.
    var cacheKey: String {
        folderID.map(String.init) ?? "all"
    }
}

@MainActor
@Observable
final class LibraryScopeStore {
    private static let defaultsKey = "libraryScopeFolderID"
    private static let foldersKey = "libraryFolders"

    private(set) var folders: [MusicFolder] = []

    /// Bumped on every change so views can key `.task(id:)` on it and reload.
    private(set) var generation = 0

    var scope: LibraryScope = .all {
        didSet {
            guard scope != oldValue else { return }
            generation += 1
            if !isRestoring { SettingsLog.changed("Browsing", from: oldValue.logName, to: scope.logName) }
            // Written by hand rather than with @AppStorage: that is a
            // DynamicProperty and only works inside a View.
            defaults.set(scope.folderID ?? 0, forKey: Self.defaultsKey)
        }
    }

    private let defaults: UserDefaults
    /// Set while a saved choice is put back, which is not a change anyone made.
    @ObservationIgnored private var isRestoring = false

    /// Starts from the folders the server last named. The server's list arrives near the
    /// end of launch, and until then every library choice read as "all": Home built the
    /// mixes from both libraries with one chosen, and never rebuilt them, because the
    /// choice itself had not changed.
    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        if let data = defaults.data(forKey: Self.foldersKey),
           let saved = try? JSONDecoder().decode([MusicFolder].self, from: data) {
            folders = saved
            scope = Self.restored(defaults.integer(forKey: Self.defaultsKey), in: saved)
        }
    }

    /// Adopts the server's folder list, then restores the saved selection. A saved
    /// id that no longer exists on the server falls back to `.all` rather than
    /// silently filtering everything out.
    func adopt(folders: [MusicFolder]) {
        self.folders = folders
        if let data = try? JSONEncoder().encode(folders) {
            defaults.set(data, forKey: Self.foldersKey)
        }
        isRestoring = true
        scope = Self.restored(defaults.integer(forKey: Self.defaultsKey), in: folders)
        isRestoring = false
    }

    private static func restored(_ savedID: Int, in folders: [MusicFolder]) -> LibraryScope {
        guard savedID != 0, let match = folders.first(where: { $0.id == savedID }) else { return .all }
        return .folder(id: match.id, name: match.name)
    }

    /// Where the daily mixes come from: the chosen library, as everything else (#63). One
    /// answer for every caller: the playback controller grows a mix, and tops up the shelf,
    /// from the same library the shelf was built from.
    var mixScope: LibraryScope { scope }

    /// A single-library server needs no control at all.
    var isSwitchable: Bool { folders.count > 1 }

    var options: [LibraryScope] {
        [.all] + folders.map { .folder(id: $0.id, name: $0.name) }
    }
}
