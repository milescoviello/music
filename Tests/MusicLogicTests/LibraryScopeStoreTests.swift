import Foundation
import Testing

@testable import MusicLogic

/// The library choices, which must be right from the first frame rather than once the
/// server's folder list arrives near the end of launch.
@MainActor
struct LibraryScopeStoreTests {
    private let folders = [MusicFolder(id: 2, name: "Music"), MusicFolder(id: 1, name: "My Music")]

    private func defaults() -> UserDefaults {
        UserDefaults(suiteName: "test-\(UUID().uuidString)")!
    }

    @Test func theMixesFollowTheChosenLibrary() {
        let store = LibraryScopeStore(defaults: defaults())
        store.adopt(folders: folders)
        #expect(store.mixScope == .all)
        store.scope = .folder(id: 1, name: "My Music")
        #expect(store.mixScope == .folder(id: 1, name: "My Music"))
    }

    @Test func theBrowsingLibraryIsRestoredAtLaunchToo() {
        let saved = defaults()
        let first = LibraryScopeStore(defaults: saved)
        first.adopt(folders: folders)
        first.scope = .folder(id: 1, name: "My Music")

        #expect(LibraryScopeStore(defaults: saved).scope == .folder(id: 1, name: "My Music"))
    }

    @Test func aFolderTheServerNoLongerHasMeansAll() {
        let saved = defaults()
        let first = LibraryScopeStore(defaults: saved)
        first.adopt(folders: folders)
        first.scope = .folder(id: 1, name: "My Music")

        let relaunched = LibraryScopeStore(defaults: saved)
        relaunched.adopt(folders: [MusicFolder(id: 2, name: "Music")])
        #expect(relaunched.scope == .all)
    }
}
