import SwiftUI

/// Everything that can be pushed. Registered once per `NavigationStack` via
/// `.musicDestinations()`.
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
    /// A downloaded album or playlist, by `DownloadFolders.Folder.id`: the folder itself is
    /// rebuilt as tracks land, and a route carrying a copy would freeze it.
    case downloadFolder(String)
    case settings
    case audioSettings
    case equalizer
    case streamingSettings
    case experienceSettings
    case sonicSettings
    case requestMusic(String)
    case requestSettings
    /// Music asked for from the app (`GrabService`), and one request by id.
    case requests
    case grabRequest(String)
    /// slskd, its downloads and the imports (`SoulseekMonitorView`).
    case soulseek
    case offlineSettings
    case remoteControl
    case diagnostics
    case stats
    /// One artist, album or song in the play log (`ListeningSubject`), and one day of it.
    case listening(ListeningSubject)
    case listeningDay(Date)
    /// By id rather than by value: the mix itself lives in `DailyMixes`, which is
    /// rebuilt daily, and a route carrying 25 songs would pin a stale copy.
    case dailyMix(String)
    case rediscover
    /// The first year of the decade: 1990 means 1990-1999.
    case decade(Int)
    case tripMode
    case lyricSearch(String)
    case vibePlaylist
    case libraryHealth
    case duplicateAlbums
    case dailyMixes
    case stations
    case mixBuilder(MixBuilderKind)
    case sonicAdventure(Song)
    case libraryFacet(LibraryFacet)
    case albumCollection(title: String, albums: [Album])
    case charts
    case tracks
    /// Nil for the top level.
    case folder(FolderRef?)
}

extension View {
    /// Attach to the root container **inside** each `NavigationStack`, exactly once.
    ///
    /// Placing `navigationDestination` inside a lazy container (a `LazyVGrid` cell or
    /// a `List` row) is the classic bug: the modifier is not registered until that
    /// row materialises, so links from rows that scrolled past silently do nothing.
    func musicDestinations() -> some View {
        navigationDestination(for: Destination.self) { destination in
            DestinationPage(destination: destination)
                // The cover's colours behind every pushed page, as behind the tab roots.
                .pageBackdrop()
        }
    }
}

/// The page a destination opens.
private struct DestinationPage: View {
    let destination: Destination

    var body: some View {
        switch destination {
        case let .album(ref):
            AlbumDetailView(album: ref)
        case let .artist(ref):
            ArtistDetailView(artist: ref)
        case let .playlist(ref):
            PlaylistDetailView(playlist: ref)
        case let .genre(name):
            GenreDetailView(genre: name)
        case let .albums(sort):
            AlbumListView(initialSort: sort)
        case .artists:
            ArtistListView()
        case .playlists:
            PlaylistListView()
        case .genres:
            GenreListView()
        case .favorites:
            FavoritesView()
        case .downloads:
            DownloadsView()
        case let .downloadFolder(id):
            DownloadFolderView(folderID: id)
        case .settings:
            SettingsView()
        case .audioSettings:
            AudioSettingsView()
        case .equalizer:
            EqualizerView()
        case .streamingSettings:
            StreamingSettingsView()
        case .experienceSettings:
            ExperienceSettingsView()
        case .sonicSettings:
            SonicSettingsView()
        case let .requestMusic(prefill):
            MusicRequestView(initialText: prefill)
        case .requestSettings:
            MusicRequestSettingsView()
        case .requests:
            RequestsView()
        case let .grabRequest(id):
            RequestDetailView(requestID: id)
        case .soulseek:
            SoulseekMonitorView()
        case .offlineSettings:
            OfflineSettingsView()
        case .remoteControl:
            RemotePlayersSettingsView()
        case .diagnostics:
            DiagnosticsView()
        case .stats:
            StatsView()
        case let .listening(subject):
            ListeningDetailView(subject: subject)
        case let .listeningDay(date):
            ListeningDayView(date: date)
        case let .dailyMix(id):
            DailyMixView(mixID: id)
        case .rediscover:
            RediscoverView()
        case let .decade(start):
            AlbumListView(decade: start)
        case .tripMode:
            TripModeView()
        case let .lyricSearch(prefill):
            LyricSearchView(initialQuery: prefill)
        case .vibePlaylist:
            VibePlaylistView()
        case .libraryHealth:
            LibraryHealthView()
        case .duplicateAlbums:
            DuplicateAlbumsView()
        case .dailyMixes:
            DailyMixesView()
        case .stations:
            StationsView()
        case let .mixBuilder(kind):
            MixBuilderView(kind: kind)
        case let .sonicAdventure(song):
            SonicAdventureView(start: song)
        case let .libraryFacet(facet):
            LibraryFacetView(facet: facet)
        case let .albumCollection(title, albums):
            AlbumCollectionView(title: title, albums: albums)
        case .charts:
            // Charts is part of Stats now; the destination stays for links made before.
            StatsView()
        case .tracks:
            TracksView()
        case let .folder(ref):
            FolderView(folder: ref)
        }
    }
}
