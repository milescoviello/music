import SwiftUI
import UIKit

/// Settings → Server API: the home server's music API, under keys (`ServerLink`). This
/// iPhone's own key, from its sign-in, makes the others: one per integration, each with only
/// the powers it needs, shown once when made.
struct ServerApiView: View {
    @State private var keys: [ServerLink.APIKey] = []
    @State private var problem: String?
    @State private var name = ""
    @State private var scopes: Set<String> = ["read"]
    @State private var made: (name: String, token: String)?
    @State private var revoking: ServerLink.APIKey?
    @State private var copied = false

    private var link: ServerLink { ServerLink.shared }

    var body: some View {
        List {
            Section {
                LabeledContent("Server", value: status)
                if let base = link.base {
                    Link("Admin Page", destination: base.appendingPathComponent("admin"))
                    Link("API Reference", destination: base.appendingPathComponent("docs"))
                }
            } footer: {
                Text("One address for everything that wants your music: Home Assistant, Shortcuts, scripts, bots and Claude. Home network and Tailscale only.")
            }

            Section("Keys") {
                if keys.isEmpty, problem == nil { Text("No keys yet").foregroundStyle(.secondary) }
                ForEach(keys) { key in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(key.name)
                        Text("\(key.scopes.joined(separator: ", ")) · \(used(key))")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    .swipeActions {
                        if key.device != RemoteControlServer.shared.serverID {
                            Button("Revoke", role: .destructive) { revoking = key }
                        }
                    }
                }
                if let problem { Text(problem).font(.footnote).foregroundStyle(.red) }
            }

            Section {
                TextField("What it's for", text: $name)
                ForEach(ServerLink.scopes, id: \.self) { scope in
                    Toggle(isOn: Binding(
                        get: { scopes.contains(scope) },
                        set: { on in if on { scopes.insert(scope) } else { scopes.remove(scope) } }
                    )) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(scope.capitalized)
                            Text(Self.explain(scope)).font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                }
                Button("Make Key") { Task { await make() } }
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || !link.isAdmin)
            } header: {
                Text("Make a Key")
            } footer: {
                Text("Only the powers it needs. Read comes with any of them.")
            }

            if let base = link.base {
                Section {
                    Button(copied ? "Copied" : "Copy the MCP Address") {
                        UIPasteboard.general.string = base.appendingPathComponent("mcp").absoluteString
                        copied = true
                    }
                } header: {
                    Text("Claude and Hermes")
                } footer: {
                    Text("The server is an MCP server at /mcp. Make a key for it (Admin: it asks before deleting anything) and give both to Claude Code or Hermes.")
                }
            }
        }
        .navigationTitle("Server API")
        .task { await reload() }
        .refreshable { await reload() }
        .alert("Key for “\(made?.name ?? "")”", isPresented: Binding(get: { made != nil }, set: { if !$0 { made = nil } })) {
            Button("Copy") { UIPasteboard.general.string = made?.token; made = nil }
            Button("Done", role: .cancel) { made = nil }
        } message: {
            Text("Copy it now: it isn't shown again.\n\n\(made?.token ?? "")")
        }
        .confirmationDialog("Revoke “\(revoking?.name ?? "")”?", isPresented: Binding(get: { revoking != nil }, set: { if !$0 { revoking = nil } }),
                            titleVisibility: .visible) {
            Button("Revoke", role: .destructive) {
                guard let key = revoking else { return }
                revoking = nil
                Task {
                    do { try await link.revokeKey(key.id) } catch { problem = error.localizedDescription }
                    await reload()
                }
            }
        } message: {
            Text("Anything using it stops working.")
        }
    }

    private var status: String {
        switch link.status {
        case .linked: link.base?.host ?? "Linked"
        case .linking: "Linking…"
        case .off: "Not linked"
        case .unavailable(let why): why
        }
    }

    private func reload() async {
        do {
            keys = try await link.keys()
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
    }

    private func make() async {
        do {
            let result = try await link.makeKey(name: name.trimmingCharacters(in: .whitespaces), scopes: Array(scopes))
            made = (result.key.name, result.token)
            name = ""
        } catch {
            problem = error.localizedDescription
        }
        await reload()
    }

    private func used(_ key: ServerLink.APIKey) -> String {
        guard let last = key.lastUsed else { return "never used" }
        return "used " + Date(timeIntervalSince1970: last).formatted(.relative(presentation: .named))
    }

    static func explain(_ scope: String) -> String {
        switch scope {
        case "read": "See the library, devices, history and stats"
        case "play": "Control playback on your devices"
        case "library": "Likes, ratings and playlists"
        case "get": "Get music from Soulseek, find lyrics"
        default: "Everything, deleting included"
        }
    }

    @MainActor static var summary: String {
        switch ServerLink.shared.status {
        case .linked: ServerLink.shared.isAdmin ? "Linked" : "Linked, can't make keys"
        case .linking: "Linking…"
        case .off: "Off"
        case .unavailable: "Unavailable"
        }
    }
}

/// Under the device list: whether this iPhone is linked to the home server, and the devices
/// it knows of there.
struct ServerLinkSummary: View {
    private var link: ServerLink { ServerLink.shared }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            switch link.status {
            case .linked:
                let others = link.devices.filter(\.online).map(\.name)
                Text(others.isEmpty ? "Linked to the home server." : "Linked to the home server, with \(others.joined(separator: ", ")).")
            case .linking:
                Text("Linking to the home server…")
            case .off:
                Text("Not linked to the home server.")
            case .unavailable(let why):
                Text("Home server: \(why).")
            }
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, Metrics.gutter)
        .padding(.vertical, 8)
        .background(.bar)
    }
}
