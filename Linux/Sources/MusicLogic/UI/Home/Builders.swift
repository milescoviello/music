import CGtk
import Foundation

/// Plexamp's Sonic Adventure: from one track to another, through what lies between.
@MainActor
enum SonicAdventure {
    static func make(_ env: Env, start: Song) -> NavigationPage {
        let app = env.app
        let entry = SearchEntry(placeholder: "Where to?").searchDelay(250)
        let fromRow = SongRowView(env, style: .artwork)
        fromRow.bind(start)
        let results = ListBox()
        let alive = results.liveness
        var building = false

        entry.onSearch { text in
            let trimmed = text.trimmingCharacters(in: .whitespaces)
            results.removeAll()
            guard !trimmed.isEmpty else { return }
            Task { @MainActor in
                let found = try? await app.client.search(query: trimmed, artistCount: 0, albumCount: 0, songCount: 30, scope: app.scope.scope)
                guard alive.isAlive else { return }
                results.removeAll()
                for song in (found?.songs ?? []).filter({ $0.id != start.id }) {
                    let row = SongRowView(env, style: .artwork)
                    row.bind(song)
                    let spinner = Spinner().size(16).visible(false)
                    let content = Box.horizontal(spacing: 6) {
                        row.root.hexpand()
                        spinner
                    }
                    results.append(content) {
                        guard !building else { return }
                        building = true
                        spinner.isVisible = true
                        Task { @MainActor in
                            await app.stations.playAdventure(from: start, to: song)
                            building = false
                            guard alive.isAlive else { return }
                            spinner.isVisible = false
                            env.navigation.pop()
                        }
                    }
                }
            }
        }

        let body = Box.vertical(spacing: 18) {
            Label("From", "heading")
            ListBox().append(fromRow.root)
            Label("""
            Plexamp walks a map of how tracks sound. Navidrome has no such map, so the way is \
            found through what your server considers related to each end: tracks near the start, \
            then near both, then near the destination.
            """, "caption", "dim").wrap()
            Label("To", "heading")
            entry
            results
        }.margin(horizontal: 12, vertical: 18)
        entry.onMap { entry.grabFocus() }
        return Page.make("Sonic Adventure", content: body)
    }
}
