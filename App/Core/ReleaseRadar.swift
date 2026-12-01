import Foundation
import Observation

/// New releases by the artists actually played, that the library does not have, from the
/// sonic service's radar; one tap gets one, lossless, from Soulseek.
@MainActor
@Observable
final class ReleaseRadar {
    private static let requestedKey = "radar.requested"

    private(set) var items: [SonicClient.RadarItem] = []
    /// The service is working out a newer answer; asked again in a minute and a half.
    private(set) var isRefreshing = false
    /// Asked for already, by release id, so a card says so.
    private(set) var requested: Set<String>

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var lastLoad: Date?

    init() {
        requested = Set(UserDefaults.standard.stringArray(forKey: Self.requestedKey) ?? [])
    }

    func attach(_ appState: AppState) {
        self.appState = appState
    }

    /// At most every ten minutes: the service's answer changes once a day.
    func load() async {
        guard let appState else { return }
        if let lastLoad, Date.now.timeIntervalSince(lastLoad) < 600 { return }
        lastLoad = .now
        guard let answer = try? await SonicClient(configuration: appState.sonic.configuration).radar() else {
            lastLoad = nil
            return
        }
        items = answer.items
        isRefreshing = answer.refreshing
        if answer.refreshing {
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: 90 * 1_000_000_000)
                self?.lastLoad = nil
                await self?.load()
            }
        }
    }

    /// Whether a release can be got now: the service that gets music answers. Hermes did
    /// this once, set up in a Settings screen cut on 11-29, which left the shelf pointing at
    /// a setting that was no longer there (found 12-01).
    var canRequest: Bool { appState?.grab.isAvailable ?? false }

    /// Which library a release goes into: the one music was last got for.
    var library: SonicClient.Library { appState?.grab.lastLibrary ?? .music }

    func request(_ item: SonicClient.RadarItem) async -> Bool {
        guard let appState else { return false }
        let ask = SonicClient.GrabAsk(kind: .album, artist: item.artist, title: item.title, library: library,
                                      year: String(item.date.prefix(4)))
        let sent = (try? await appState.grab.ask(ask)) != nil
        if sent {
            requested.insert(item.id)
            UserDefaults.standard.set(Array(requested), forKey: Self.requestedKey)
        }
        await Diagnostics.shared.record("radar", "\(sent ? "requested" : "could not request") “\(item.title)” by \(item.artist)")
        return sent
    }

    /// What tapping a release says, on both apps.
    static func offer(_ item: SonicClient.RadarItem, canRequest: Bool) -> String {
        if item.upcoming { return "\(detail(item)). It can be got once it is out." }
        guard canRequest else { return "\(detail(item)). Getting music is not reachable right now." }
        return "\(detail(item)). A lossless copy from Soulseek, into the library music was last got for."
    }

    /// "Single · Oct 10", or "EP · Coming Dec 1".
    static func detail(_ item: SonicClient.RadarItem) -> String {
        let parser = DateFormatter()
        parser.calendar = Calendar(identifier: .gregorian)
        parser.locale = Locale(identifier: "en_US_POSIX")
        parser.dateFormat = "yyyy-MM-dd"
        guard let date = parser.date(from: item.date) else { return item.type }
        let shown = DateFormatter()
        shown.setLocalizedDateFormatFromTemplate(
            Calendar.current.isDate(date, equalTo: .now, toGranularity: .year) ? "MMM d" : "MMM d yyyy"
        )
        return "\(item.type) · \(item.upcoming ? "Coming " : "")\(shown.string(from: date))"
    }
}
