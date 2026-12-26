import SwiftUI

struct PlayableSongRow: View {
    @Environment(AppState.self) private var appState
    @Environment(ArtworkStore.self) private var artwork

    let songs: [Song]
    let index: Int
    let source: String

    var style: SongRow.Style = .withArtwork
    var showsNavigation = true
    var trailing: String?
    var listArtist: String?
    var selection: SongSelection?
    var onPlay: (() -> Void)?
    /// This row's own swipe: a second `.swipeActions` for the same edge, put on from outside, leaves
    /// which one iOS shows undefined.
    var onRemove: (() -> Void)?
    var onAdd: (() -> Void)?
    /// For a row in a `ScrollView`, where `.swipeActions` does nothing. A parameter, not an environment
    /// value, so it cannot reach the `List` screens pushed from there.
    var swipesOutsideList = false

    private var song: Song { songs[index] }

    var body: some View {
        Group {
            if let selection, selection.isActive {
                selectableRow(selection)
            } else {
                playableRow
            }
        }
        .onAppear {
            guard case .withArtwork = style, index + 1 < songs.count else { return }
            artwork.prefetch(songs[(index + 1)..<min(index + 16, songs.count)].lazy.map(\.coverArt), size: .thumb)
        }
    }

    private func selectableRow(_ selection: SongSelection) -> some View {
        let isChosen = selection.chosen.contains(song.id)

        return Button {
            selection.toggle(song.id)
        } label: {
            HStack(spacing: Metrics.itemSpacing) {
                Image(systemName: isChosen ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(isChosen ? Color.appTint : .secondary)
                SongRow(song: song, style: style, isCurrent: false, trailing: trailing, listArtist: listArtist)
            }
        }
        .buttonStyle(.plain)
    }

    private var playableRow: some View {
        HStack(spacing: Metrics.itemSpacing) {
            Button {
                appState.player.play(songs: songs, startingAt: index, source: source)
                onPlay?()
            } label: {
                SongRow(
                    song: song,
                    style: style,
                    isCurrent: song.isSameRecording(as: appState.player.currentSong),
                    trailing: trailing,
                    listArtist: listArtist
                )
            }
            .buttonStyle(.plain)
            if let onAdd {
                Button("Add \(song.title)", systemImage: "plus.circle", action: onAdd)
                    .labelStyle(.iconOnly)
                    .font(.title3)
                    .buttonStyle(.borderless)
            }
        }
        .contextMenu {
            SongMenu(song: song, showsNavigation: showsNavigation)
        }
        .swipeActions(edge: .leading, allowsFullSwipe: true) {
            Button {
                appState.player.playNext([song])
            } label: {
                Label("Play Next", systemImage: "text.insert")
            }
            .tint(.appTint)
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if let onRemove {
                Button(role: .destructive, action: onRemove) {
                    Label("Remove", systemImage: "minus.circle")
                }
            } else {
                Button {
                    appState.player.append([song])
                } label: {
                    Label("Queue", systemImage: "text.append")
                }
                .tint(.gray)
            }
        }
        .modifier(RowSwipe(
            isEnabled: swipesOutsideList,
            leading: .init(title: "Play Next", systemImage: "text.insert", tint: .appTint) {
                appState.player.playNext([song])
            },
            trailing: onRemove.map { remove in
                .init(title: "Remove", systemImage: "minus.circle", tint: .red, perform: remove)
            } ?? .init(title: "Queue", systemImage: "text.append", tint: .gray) {
                appState.player.append([song])
            }
        ))
    }
}
