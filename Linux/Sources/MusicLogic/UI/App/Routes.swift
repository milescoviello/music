import Foundation

/// Everything that can be opened as a page: the phone's `Destination`, case for case, so
/// the Core's `Navigator` and the screens agree on what a route is.
enum Destination: Hashable {
    case album(AlbumRef)
    case artist(ArtistRef)
    case playlist(PlaylistRef)
    case genre(String)
    case albums(AlbumSort)
    case artists
    case playlists
    case genres
    case favorites
    case downloads
    /// A downloaded album or playlist, by `DownloadFolders.Folder.id`.
    case downloadFolder(String)
    case settings
    case audioSettings
    case equalizer
    case streamingSettings
    case experienceSettings
    case sonicSettings
    /// Music asked for from the app (`GrabService`), and one request by id.
    case requests
    case grabRequest(String)
    /// slskd, its downloads and the imports (`SoulseekPage`).
    case soulseek
    case offlineSettings
    case remoteControl
    /// The home server's music API: keys, and how Claude and Hermes connect (`ServerApiPage`).
    case serverAPI
    case diagnostics
    case stats
    /// Two songs side by side, and the ranking picks make (`ComparePage`).
    case rank(RankScope)
    /// One artist, album or song in the play log (`ListeningSubject`), and one day of it.
    case listening(ListeningSubject)
    case listeningDay(Date)
    /// Wrapped for one year.
    case recap(Int)
    /// By id: the mix itself lives in `DailyMixes`, which is rebuilt daily.
    case dailyMix(String)
    /// The first year of the decade: 1990 means 1990-1999.
    case decade(Int)
    case dailyMixes
    case stations
    case sonicAdventure(Song)
    case libraryFacet(LibraryFacet)
    case albumCollection(title: String, albums: [Album])
    case charts
    case tracks
    /// Nil for the top level.
    case folder(FolderRef?)
}

/// Plexamp's library categories that Navidrome has no list for, cut from `LibraryIndex`.
enum LibraryFacet: String, Hashable, Sendable, CaseIterable {
    case compilations, soundtracks, live, singles, labels, moods

    var title: String {
        switch self {
        case .compilations: return "Compilations"
        case .soundtracks: return "Soundtracks"
        case .live: return "Live"
        case .singles: return "Singles & EPs"
        case .labels: return "Record Labels"
        case .moods: return "Moods"
        }
    }

    var icon: String {
        switch self {
        case .compilations: return "view-dual-symbolic"
        case .soundtracks: return "camera-video-symbolic"
        case .live: return "audio-input-microphone-symbolic"
        case .singles: return "media-optical-symbolic"
        case .labels: return "music-tag-symbolic"
        case .moods: return "face-smile-symbolic"
        }
    }
}

struct FolderRef: Hashable, Sendable {
    let id: String
    let name: String
}
