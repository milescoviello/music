import CGtk
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// Home's Shows Near You: concerts coming up by the artists played most (`NearbyShows`).
/// A card opens the ticket page in the browser.
@MainActor
enum ShowsShelf {
    static func make(_ env: Env) -> Widget? {
        let items = env.app.shows.items
        guard !items.isEmpty else { return nil }
        return Shelf.make("Shows Near You", cards: items.map { card(env, $0) })
    }

    private static func card(_ env: Env, _ show: SonicClient.Show) -> Widget {
        let side = AlbumCardView.side
        let artwork = ArtworkView(env.app, size: .card, side: side, shape: .card)
        artwork.showRemote(fallback: show.artist) {
            guard let image = show.image, let url = URL(string: image) else { return nil }
            return try? await URLSession.shared.loggedData(from: url).0
        }
        let box = Box.vertical(spacing: 6) {
            artwork.root
            Label(show.artist, "card-title").ellipsize().maxWidthChars(1).hexpand()
            Label(NearbyShows.when(show), "card-subtitle", "accent").ellipsize().maxWidthChars(1)
            Label(NearbyShows.place(show), "caption", "dim-label").ellipsize().maxWidthChars(1)
        }
        box.size(width: side).halign(GTK_ALIGN_CENTER)
        box.keep(artwork)
        return Button(child: box, "card-button", "flat") {
            g_app_info_launch_default_for_uri(show.url, nil, nil)
        }.tooltip(show.name)
    }
}
