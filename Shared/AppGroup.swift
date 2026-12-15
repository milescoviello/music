import Foundation

/// The container the app and its widgets share: an App Group the signing profiles allow.
///
/// Its name is not this project's to choose -- the phone signs the app with profiles that
/// list the groups each may use -- so it is read from them: the app's and each extension's,
/// embedded in each bundle. A signer that gives the app and the widgets profiles of their
/// own may list other groups in each, so the group chosen is one every profile lists, else
/// the first this process's own allows. Nil when none allows one, and the widgets then say
/// to open the app.
enum AppGroup {
    /// The groups each profile in the app allows, this process's own first.
    static let profiles: [[String]] = {
        let bundle = Bundle.main.bundleURL
        let isExtension = bundle.pathExtension == "appex"
        // An extension sits in Music.app/PlugIns/x.appex.
        let app = isExtension ? bundle.deletingLastPathComponent().deletingLastPathComponent() : bundle
        let plugins = (try? FileManager.default.contentsOfDirectory(
            at: app.appendingPathComponent("PlugIns"), includingPropertiesForKeys: nil
        )) ?? []
        let bundles = [bundle] + (isExtension ? [app] : [])
            + plugins.filter { $0.pathExtension == "appex" && $0.lastPathComponent != bundle.lastPathComponent }
        return bundles.compactMap { applicationGroups(in: $0.appendingPathComponent("embedded.mobileprovision")) }
    }()

    static let identifier: String? = {
        if let chosen = choose(from: profiles) { return chosen }
        #if targetEnvironment(simulator)
        // A simulator build has no profile; it is given this group in its entitlements,
        // so the widgets can be seen working there.
        return "group.com.milescoviello.music.simulator"
        #else
        return nil
        #endif
    }()

    /// The first group of the first profile that every profile lists, else the first group
    /// of the first profile with one. Groups with a wildcard are not names to open.
    static func choose(from profiles: [[String]]) -> String? {
        let named = profiles.map { $0.filter { !$0.contains("*") } }
        let own = named.first(where: { !$0.isEmpty }) ?? []
        return own.first { group in named.allSatisfy { $0.contains(group) } } ?? own.first
    }

    /// For the log: whether the app and its widgets can share the container, and if not, why.
    static var standing: String {
        guard let identifier else {
            return profiles.isEmpty ? "No signing profile read" : "No App Group in the \(profiles.count) signing profiles"
        }
        guard container != nil else { return "The App Group has no container" }
        let without = profiles.filter { !$0.contains(identifier) }.count
        return without == 0 ? "Sharing a container (\(profiles.count) signing profiles)"
            : "\(without) of \(profiles.count) signing profiles lack the App Group the app uses"
    }

    static var container: URL? {
        identifier.flatMap { FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: $0) }
    }

    /// Settings both sides read and write: the widget's button presses on their way to the app.
    static var defaults: UserDefaults? {
        identifier.flatMap { UserDefaults(suiteName: $0) }
    }

    /// The groups a provisioning profile allows, from the plist inside its signature.
    static func applicationGroups(in url: URL) -> [String]? {
        guard let data = try? Data(contentsOf: url),
              let start = data.range(of: Data("<?xml".utf8)),
              let end = data.range(of: Data("</plist>".utf8), in: start.lowerBound..<data.endIndex),
              let plist = try? PropertyListSerialization.propertyList(
                  from: data.subdata(in: start.lowerBound..<end.upperBound), format: nil
              ) as? [String: Any],
              let entitlements = plist["Entitlements"] as? [String: Any]
        else { return nil }
        return entitlements["com.apple.security.application-groups"] as? [String] ?? []
    }
}
