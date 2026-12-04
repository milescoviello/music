import Foundation
import Security

/// Minimal Keychain wrapper for the credentials this app stores.
///
/// The app is re-signed roughly weekly (free Apple developer certificate), and a
/// reinstall keeps the same bundle identifier, so the Keychain item survives --
/// unlike anything kept only in the app container.
enum Keychain {
    private static let service = "com.milescoviello.music"
    private static let account = "server-credentials"
    private static let remoteAccount = "remote-players"

    static func save(_ credentials: SubsonicClient.Credentials) {
        guard let data = try? JSONEncoder().encode(credentials) else { return }

        // SecItemUpdate cannot create, and SecItemAdd cannot replace, so delete
        // first and add: the simplest correct write for a single item.
        clear()

        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlock,
        ]

        SecItemAdd(query as CFDictionary, nil)
    }

    static func loadCredentials() -> SubsonicClient.Credentials? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]

        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess,
              let data = item as? Data
        else {
            return nil
        }

        return try? JSONDecoder().decode(SubsonicClient.Credentials.self, from: data)
    }

    static func clear() {
        delete(account: account)
    }

    // MARK: - Remote players
    //
    // The computers this phone has paired with, each with the token it was given. As
    // they are, encoded by `RemotePlayers`, which owns their shape.

    static func saveRemotePlayers(_ data: Data) {
        write(data, account: remoteAccount)
    }

    static func loadRemotePlayers() -> Data? {
        read(account: remoteAccount)
    }

    /// This device's key for the home server's music API (`ServerLink`), with the scopes it
    /// holds and the sign-in it came from. Nil clears it.
    static func saveServerLink(_ data: Data?) {
        if let data {
            write(data, account: "server-link")
        } else {
            delete(account: "server-link")
        }
    }

    static func loadServerLink() -> Data? {
        read(account: "server-link")
    }

    /// The devices paired to control this phone, with their tokens: the desktop's item.
    static func saveRemoteDevices(_ devices: [RemoteControlServer.Device]) {
        guard let data = try? JSONEncoder().encode(devices) else { return }
        write(data, account: "remote-devices")
    }

    static func loadRemoteDevices() -> [RemoteControlServer.Device] {
        guard let data = read(account: "remote-devices") else { return [] }
        return (try? JSONDecoder().decode([RemoteControlServer.Device].self, from: data)) ?? []
    }

    // MARK: - Plumbing

    private static func write(_ data: Data, account: String) {
        // SecItemUpdate cannot create and SecItemAdd cannot replace, so delete first.
        delete(account: account)

        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlock,
        ]
        SecItemAdd(query as CFDictionary, nil)
    }

    private static func read(account: String) -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]

        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess else {
            return nil
        }
        return item as? Data
    }

    private static func delete(account: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        SecItemDelete(query as CFDictionary)
    }
}
