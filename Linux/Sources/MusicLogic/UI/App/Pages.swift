import Foundation

/// Every page the app can open, by destination: the phone's `musicDestinations()`.
@MainActor
enum Pages {
    /// The first page of each sidebar section.
    static func root(_ section: Shell.Section, env: Env) -> NavigationPage {
        switch section {
        case .home: return HomePage.make(env)
        case .library: return LibraryHub.make(env)
        case .search: return SearchPage.make(env)
        case .downloads: return DownloadsPage.make(env)
        case .settings: return SettingsPages.root(env)
        }
    }

    static func make(_ destination: Destination, env: Env) -> NavigationPage {
        switch destination {
        case let .album(ref):
            return AlbumPage.make(env, album: ref)
        case let .albums(sort):
            return AlbumList.make(env, sort: sort)
        case let .decade(start):
            return AlbumList.make(env, decade: start)
        case .artists:
            return ArtistList.make(env)
        case let .artist(ref):
            return ArtistPage.make(env, artist: ref)
        case .playlists:
            return PlaylistList.make(env)
        case let .playlist(ref):
            return PlaylistPage.make(env, playlist: ref)
        case .genres:
            return GenreList.make(env)
        case let .genre(name):
            return GenrePage.make(env, genre: name)
        case .favorites:
            return FavoritesPage.make(env)
        case let .folder(ref):
            return FolderPage.make(env, folder: ref)
        case .tracks:
            return TracksPage.make(env)
        case let .libraryFacet(facet):
            return LibraryFacetPage.make(env, facet: facet)
        case let .albumCollection(title, albums):
            return AlbumCollection.make(env, title: title, albums: albums)
        case .dailyMixes:
            return MixPages.list(env)
        case let .dailyMix(id):
            return MixPages.mix(env, id: id)
        case .stations:
            return MixPages.stations(env)
        case let .mixBuilder(kind):
            return MixBuilder.make(env, kind: kind)
        case let .sonicAdventure(song):
            return SonicAdventure.make(env, start: song)
        case .rediscover:
            return RediscoverPage.make(env)
        case .tripMode:
            return TripModePage.make(env)
        case .stats:
            return StatsPage.make(env)
        case let .listening(subject):
            return ListeningPage.make(env, subject: subject)
        case let .listeningDay(date):
            return ListeningDayPage.make(env, date: date)
        case .recap:
            return RecapPage.make(env)
        case .charts:
            // Charts is part of Stats now; the route stays for links made before.
            return StatsPage.make(env)
        case .downloads:
            return DownloadsPage.make(env)
        case let .downloadFolder(id):
            return DownloadFolderPage.make(env, id: id)
        case .settings:
            return SettingsPages.root(env)
        case .audioSettings:
            return SettingsPages.audio(env)
        case .equalizer:
            return SettingsPages.equalizer(env)
        case .streamingSettings:
            return SettingsPages.streaming(env)
        case .experienceSettings:
            return SettingsPages.experience(env)
        case .sonicSettings:
            return SettingsPages.sonic(env)
        case .offlineSettings:
            return SettingsPages.offline(env)
        case .remoteControl:
            return RemoteControlPage.make(env)
        case .diagnostics:
            return SettingsPages.diagnostics(env)
        case let .requestMusic(text):
            return HermesPages.request(env, prefill: text)
        case .requestSettings:
            return HermesPages.requestSettings(env)
        case .requests:
            return RequestsPage.make(env)
        case let .grabRequest(id):
            return RequestPage.make(env, id: id)
        case .soulseek:
            return SoulseekPage.make(env)
        case let .lyricSearch(query):
            return HermesPages.lyricSearch(env, prefill: query)
        case .vibePlaylist:
            return HermesPages.vibePlaylist(env)
        case .libraryHealth:
            return HermesPages.libraryHealth(env)
        case .duplicateAlbums:
            return DuplicateAlbumsPage.make(env)
        }
    }
}
