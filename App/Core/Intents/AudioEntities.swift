import AppIntents
import Foundation

// The library in Siri's own music types (the audio schema, iOS 27): what Siri's play, love,
// add-to-playlist and station actions (`AudioIntents`) take, in any build. The ids are the
// server's. Spotlight keeps the library once, as `LibraryItemEntity`, which the tools take;
// these are found by name through the library searched on the phone (`AudioQueries`).

@available(iOS 27.0, *)
@AppEntity(schema: .audio.song)
struct AudioSong {
    static let defaultQuery = AudioSongQuery()

    var title: String
    var artistName: String
    var albumTitle: String?
    var composerName: String?
    var internationalStandardRecordingCode: String?
    var album: AudioAlbum?
    var artists: [AudioArtist]
    var composers: [AudioArtist]

    let id: String

    var displayRepresentation: DisplayRepresentation {
        let by = albumTitle.map { "\(artistName) · \($0)" } ?? artistName
        return DisplayRepresentation(title: "\(title)", subtitle: "\(by)", synonyms: ["\(title) by \(artistName)"])
    }

    init(_ song: LibraryListing.ListedSong) {
        id = song.id
        title = song.title
        artistName = song.displayArtist ?? song.artist ?? ""
        albumTitle = song.album
        composerName = nil
        internationalStandardRecordingCode = nil
        album = song.albumId.map { AudioAlbum(id: $0, title: song.album ?? "", artistName: song.artist ?? "", artistID: song.artistId) }
        artists = song.artistId.map { [AudioArtist(id: $0, name: song.artist ?? "")] } ?? []
        composers = []
    }

    init(_ song: Song) {
        self.init(LibraryListing.ListedSong(
            id: song.id, title: song.title, artist: song.artist, displayArtist: song.displayArtist,
            artistId: song.artistId, album: song.album, albumId: song.albumId
        ))
    }
}

@available(iOS 27.0, *)
@AppEntity(schema: .audio.album)
struct AudioAlbum {
    static let defaultQuery = AudioAlbumQuery()

    var title: String
    var artistName: String
    var artists: [AudioArtist]
    var universalProductCode: String?

    let id: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(title)", subtitle: "\(artistName)", synonyms: ["\(title) by \(artistName)"])
    }

    init(id: String, title: String, artistName: String, artistID: String?) {
        self.id = id
        self.title = title
        self.artistName = artistName
        artists = artistID.map { [AudioArtist(id: $0, name: artistName)] } ?? []
        universalProductCode = nil
    }

    init(_ album: Album) {
        self.init(id: album.id, title: album.name, artistName: album.artist ?? "", artistID: album.artistId)
    }
}

@available(iOS 27.0, *)
@AppEntity(schema: .audio.artist)
struct AudioArtist {
    static let defaultQuery = AudioArtistQuery()

    var name: String

    let id: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)")
    }

    init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

@available(iOS 27.0, *)
@UnionValue
enum AudioPlaylistOwner {
    case person(IntentPerson)
    case name(String)
}

@available(iOS 27.0, *)
@AppEntity(schema: .audio.playlist)
struct AudioPlaylist {
    static let defaultQuery = AudioPlaylistQuery()

    var title: String
    var owner: AudioPlaylistOwner?
    var createdByMe: Bool?
    var curatedForMe: Bool?

    let id: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(title)", synonyms: ["\(title) playlist"])
    }

    init(_ playlist: Playlist) {
        id = playlist.id
        title = playlist.name
        owner = playlist.owner.map { .name($0) }
        createdByMe = nil
        curatedForMe = nil
    }
}

/// A song, an album, an artist or a playlist: what Siri plays, loves, or adds to a playlist.
@available(iOS 27.0, *)
@UnionValue
enum AudioItem {
    case song(AudioSong)
    case album(AudioAlbum)
    case artist(AudioArtist)
    case playlist(AudioPlaylist)
}

@available(iOS 27.0, *)
extension AudioItem {
    static var typeDisplayRepresentation: TypeDisplayRepresentation { "Music" }

    static let caseDisplayRepresentations: [Cases: DisplayRepresentation] = [
        .song: "Song", .album: "Album", .artist: "Artist", .playlist: "Playlist",
    ]

    var name: String {
        switch self {
        case let .song(song): song.title
        case let .album(album): album.title
        case let .artist(artist): artist.name
        case let .playlist(playlist): playlist.title
        }
    }

    /// The same music as the item Spotlight and the tools know, which plays it.
    var libraryItem: LibraryItemEntity {
        switch self {
        case let .song(song):
            LibraryItemEntity(LibraryListing.ListedSong(
                id: song.id, title: song.title, artist: song.artistName, displayArtist: nil,
                artistId: song.artists.first?.id, album: song.albumTitle, albumId: song.album?.id
            ))
        case let .album(album):
            LibraryItemEntity(Album(id: album.id, name: album.title, artist: album.artistName, artistId: album.artists.first?.id))
        case let .artist(artist):
            LibraryItemEntity(Artist(id: artist.id, name: artist.name))
        case let .playlist(playlist):
            LibraryItemEntity(Playlist(id: playlist.id, name: playlist.title))
        }
    }
}
