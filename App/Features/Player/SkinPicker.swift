import SwiftUI
import UniformTypeIdentifiers

enum PlayerSkin {
    static let storageKey = "player.skin"
    static let classicKey = "classic.skin"
    static let classicSidewaysKey = "classic.sideways"
    static let plainClassic = "plain"
    static let files = ["sonicskin", "wsz"].compactMap { UTType(filenameExtension: $0) } + [.zip]
}

struct SkinPicker: View {
    @Environment(AppState.self) private var appState
    @Environment(\.dismiss) private var dismiss
    @AppStorage(PlayerSkin.storageKey) private var chosen = ""
    @AppStorage(PlayerSkin.classicKey) private var classic = PlayerSkin.plainClassic
    @AppStorage(PlayerSkin.classicSidewaysKey) private var turnsToClassic = true

    var onSelect: () -> Void = {}

    @State private var skins: [ListedSkin] = []
    @State private var classics: [ListedSkin] = []
    @State private var isAdding = false
    @State private var failure: String?

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 130), spacing: 16)], spacing: 20) {
                    card(name: "Cover", isChosen: chosen.isEmpty, choose: { wear("") }) {
                        ArtworkImage(id: appState.player.currentSong?.coverArt, size: .card)
                            .aspectRatio(1, contentMode: .fit)
                    }
                    ForEach(skins, id: \.id) { skin in
                        card(name: skin.name, isChosen: chosen == skin.id, choose: { wear(skin.id) }) {
                            FaceView(worn: .skin(skin.id), coverSize: .card, isTouchable: false)
                                .aspectRatio(390 / 744, contentMode: .fit)
                                .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusCard))
                        }
                        .contextMenu {
                            if skin.isOwn {
                                Button("Remove", systemImage: "trash", role: .destructive) { remove(skin) }
                            }
                        }
                    }
                }
                .padding(20)
                classicSection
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
            .fileImporter(isPresented: $isAdding, allowedContentTypes: PlayerSkin.files) { add($0) }
            .alert("The Skin Was Not Added", isPresented: hasFailure) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(failure ?? "")
            }
        }
        .presentationDetents([.medium, .large])
        .onAppear(perform: list)
    }

    private var hasFailure: Binding<Bool> {
        Binding(get: { failure != nil }, set: { if !$0 { failure = nil } })
    }

    private var classicSection: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Classic Mode").font(.headline)
            Toggle("Show When the Phone Is Turned Sideways", isOn: $turnsToClassic)
            ForEach(classics, id: \.id) { skin in
                card(name: skin.name, isChosen: classic == skin.id, height: 116, choose: { classic = skin.id }) {
                    FaceView(worn: .classic(skin.id, playlist: false), coverSize: .thumb, isTouchable: false)
                }
                .contextMenu {
                    if skin.isOwn {
                        Button("Remove", systemImage: "trash", role: .destructive) { remove(skin) }
                    }
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.bottom, 20)
    }

    private func list() {
        skins = listedSkins()
        classics = listedClassicSkins()
    }

    private func wear(_ id: String) {
        chosen = id
        onSelect()
    }

    private func card(
        name: String,
        isChosen: Bool,
        height: CGFloat = 230,
        choose: @escaping () -> Void,
        @ViewBuilder picture: () -> some View
    ) -> some View {
        Button(action: choose) {
            VStack(spacing: 8) {
                picture()
                    .frame(height: height)
                HStack(spacing: 6) {
                    Text(name).font(.subheadline.weight(.medium)).lineLimit(1)
                    if isChosen {
                        Image(systemName: "checkmark")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(Color.appTint)
                    }
                }
            }
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }

    private func add(_ result: Result<URL, any Error>) {
        do {
            let file = try result.get()
            let isScoped = file.startAccessingSecurityScopedResource()
            defer { if isScoped { file.stopAccessingSecurityScopedResource() } }
            let added = try addSkin(path: file.path(percentEncoded: false))
            if added.isClassic { classic = added.id } else { wear(added.id) }
            list()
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
            if classic == skin.id { classic = PlayerSkin.plainClassic }
            list()
        } catch let ClipError.Failed(why) {
            failure = why
        } catch {
            failure = error.localizedDescription
        }
    }
}
