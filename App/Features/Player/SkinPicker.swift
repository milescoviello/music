import SwiftUI
import UniformTypeIdentifiers

enum PlayerSkin {
    static let storageKey = "player.skin"
    static let file = UTType(filenameExtension: "sonicskin") ?? .data
}

struct SkinPicker: View {
    @Environment(AppState.self) private var appState
    @Environment(\.dismiss) private var dismiss
    @AppStorage(PlayerSkin.storageKey) private var chosen = ""

    var onSelect: () -> Void = {}

    @State private var skins: [ListedSkin] = []
    @State private var isAdding = false
    @State private var failure: String?

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 130), spacing: 16)], spacing: 20) {
                    card("", name: "Cover") {
                        ArtworkImage(id: appState.player.currentSong?.coverArt, size: .card)
                            .aspectRatio(1, contentMode: .fit)
                    }
                    ForEach(skins, id: \.id) { skin in
                        card(skin.id, name: skin.name) {
                            FaceView(skin: skin.id, coverSize: .card, isTouchable: false)
                        }
                        .contextMenu {
                            if skin.isOwn {
                                Button("Remove", systemImage: "trash", role: .destructive) { remove(skin) }
                            }
                        }
                    }
                }
                .padding(20)
            }
            .navigationTitle("Skins")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Add a Skin", systemImage: "plus") { isAdding = true }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Close") { dismiss() }
                }
            }
            .fileImporter(isPresented: $isAdding, allowedContentTypes: [PlayerSkin.file]) { add($0) }
            .alert("The Skin Was Not Added", isPresented: hasFailure) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(failure ?? "")
            }
        }
        .presentationDetents([.medium, .large])
        .onAppear { skins = listedSkins() }
    }

    private var hasFailure: Binding<Bool> {
        Binding(get: { failure != nil }, set: { if !$0 { failure = nil } })
    }

    private func card(_ id: String, name: String, @ViewBuilder picture: () -> some View) -> some View {
        Button {
            chosen = id
            onSelect()
        } label: {
            VStack(spacing: 8) {
                picture()
                    .frame(height: 200)
                HStack(spacing: 6) {
                    Text(name).font(.subheadline.weight(.medium)).lineLimit(1)
                    if chosen == id {
                        Image(systemName: "checkmark")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(Color.appTint)
                    }
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen == id ? .isSelected : [])
    }

    private func add(_ result: Result<URL, any Error>) {
        do {
            let file = try result.get()
            let isScoped = file.startAccessingSecurityScopedResource()
            defer { if isScoped { file.stopAccessingSecurityScopedResource() } }
            chosen = try addSkin(path: file.path(percentEncoded: false))
            skins = listedSkins()
            onSelect()
        } catch let ClipError.Failed(why) {
            failure = why
        } catch {
            failure = error.localizedDescription
        }
    }

    private func remove(_ skin: ListedSkin) {
        do {
            try removeSkin(id: skin.id)
            if chosen == skin.id { chosen = "" }
            skins = listedSkins()
        } catch let ClipError.Failed(why) {
            failure = why
        } catch {
            failure = error.localizedDescription
        }
    }
}
