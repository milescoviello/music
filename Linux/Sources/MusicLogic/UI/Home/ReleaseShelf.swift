import CGtk
import Foundation

/// New releases by artists you play that the library does not have yet, from the sonic
/// service's radar. A click gets one, lossless, from Soulseek.
@MainActor
enum ReleaseShelf {
    static func make(_ env: Env) -> Widget? {
        let radar = env.app.radar
        guard !radar.items.isEmpty else { return nil }
        return Shelf.make("New Releases", cards: radar.items.map { card(env, $0) })
    }

    private static func card(_ env: Env, _ item: SonicClient.RadarItem) -> Widget {
        let radar = env.app.radar
        let side = AlbumCardView.side
        let artwork = ArtworkView(env.app, size: .card, side: side, shape: .card)
        let client = SonicClient(configuration: env.app.sonic.configuration)
        artwork.showRemote(fallback: item.title) { await client.radarCover(item) }
        let requested = radar.requested.contains(item.id)
        let detail = Label(requested ? "Requested" : ReleaseRadar.detail(item), "caption", item.upcoming ? "accent" : "dim-label")
        let box = Box.vertical(spacing: 6) {
            artwork.root
            Label(item.title, "card-title").ellipsize().maxWidthChars(1).hexpand()
            Label(item.artist, "card-subtitle").ellipsize().maxWidthChars(1)
            detail.ellipsize().maxWidthChars(1)
        }
        box.size(width: side).halign(GTK_ALIGN_CENTER)
        box.keep(artwork)
        return Button(child: box, "card-button", "flat") { ask(env, item) }
    }

    private static func ask(_ env: Env, _ item: SonicClient.RadarItem) {
        let radar = env.app.radar
        guard radar.canRequest, !item.upcoming else {
            env.toast(ReleaseRadar.offer(item, canRequest: radar.canRequest))
            return
        }
        Dialogs.alert(
            "“\(item.title)” by \(item.artist)",
            body: ReleaseRadar.offer(item, canRequest: true),
            responses: [("cancel", "Cancel", ADW_RESPONSE_DEFAULT), ("request", "Get It", ADW_RESPONSE_SUGGESTED)]
        ) { response in
            guard response == "request" else { return }
            Task { @MainActor in
                let sent = await radar.request(item)
                env.toast(sent ? "Getting “\(item.title)”" : "Couldn't ask for it")
            }
        }
    }
}
