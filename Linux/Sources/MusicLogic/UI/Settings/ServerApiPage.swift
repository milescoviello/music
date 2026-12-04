import CGtk
import Foundation

/// Settings → Server API: the home server's music API, under keys. This computer's own key
/// (from its sign-in, `ServerLink`) makes the others: one per integration, each with only
/// the powers it needs. Shown once when made; revoked here or on the server's /admin page.
@MainActor
enum ServerApiPage {
    static func make(_ env: Env) -> NavigationPage {
        let link = ServerLink.shared
        let page = PreferencesPage()

        final class State {
            var keys: [ServerLink.APIKey] = []
            var problem: String?
        }
        let state = State()
        let list = ListBox()
        let problem = Label("", "caption", "error").wrap().xalign(0)
        problem.isVisible = false

        func reload() {
            Task {
                do {
                    state.keys = try await link.keys()
                    state.problem = nil
                } catch {
                    state.problem = error.localizedDescription
                }
                fill()
            }
        }
        func fill() {
            list.removeAll()
            problem.text = state.problem ?? ""
            problem.isVisible = state.problem != nil
            if state.keys.isEmpty, state.problem == nil {
                list.append(ActionRow("No keys yet"))
            }
            for key in state.keys {
                let used = key.lastUsed.map { "used " + Self.relative($0) } ?? "never used"
                let row = ActionRow(key.name, subtitle: "\(key.scopes.joined(separator: ", ")) · \(used)")
                if key.device != RemoteControlServer.shared.serverID {
                    row.suffix(Button("Revoke", "flat") {
                        Dialogs.alert(
                            "Revoke “\(key.name)”?", body: "Anything using it stops working.",
                            responses: [("cancel", "Cancel", ADW_RESPONSE_DEFAULT), ("revoke", "Revoke", ADW_RESPONSE_DESTRUCTIVE)]
                        ) { response in
                            guard response == "revoke" else { return }
                            Task {
                                do { try await link.revokeKey(key.id) } catch { state.problem = error.localizedDescription }
                                reload()
                            }
                        }
                    }.valign(GTK_ALIGN_CENTER))
                } else {
                    row.suffix(Label("This computer", "dim"))
                }
                list.append(row)
            }
        }

        let status = ActionRow("Server")
        let statusValue = Label("", "dim").selectable()
        status.suffix(statusValue)
        status.observe {
            switch link.status {
            case .linked: statusValue.text = link.base?.absoluteString ?? "Linked"
            case .linking: statusValue.text = "Linking…"
            case .off: statusValue.text = "Not linked"
            case .unavailable(let why): statusValue.text = why
            }
        }
        page.add(PreferencesGroup("Music API", description: """
        One address for everything that wants your music: Home Assistant, Shortcuts, scripts, \
        bots, and Claude. Home network and Tailscale only. The full reference is the server's \
        /docs page; keys and webhooks are on its /admin page too.
        """) {
            status
            ActionRow("Open the Admin Page") {
                guard let base = link.base else { return }
                g_app_info_launch_default_for_uri(base.appendingPathComponent("admin").absoluteString, nil, nil)
            }.chevron()
            ActionRow("Open the API Reference") {
                guard let base = link.base else { return }
                g_app_info_launch_default_for_uri(base.appendingPathComponent("docs").absoluteString, nil, nil)
            }.chevron()
        })

        page.add(PreferencesGroup("Keys") {
            list
            problem
        })

        // Making one.
        let name = EntryRow("What It's For")
        var chosen: Set<String> = ["read"]
        let scopeRows = ServerLink.scopes.map { scope in
            SwitchRow(scope.capitalized, subtitle: Self.explain(scope), isOn: scope == "read") { on in
                if on { chosen.insert(scope) } else { chosen.remove(scope) }
            }
        }
        let make = Button("Make Key", "suggested-action", "pill") {
            let title = name.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !title.isEmpty else {
                state.problem = "Name the key first: what it's for."
                fill()
                return
            }
            Task {
                do {
                    let made = try await link.makeKey(name: title, scopes: Array(chosen))
                    show(made.token, named: made.key.name, over: list)
                    name.text = ""
                } catch {
                    state.problem = error.localizedDescription
                }
                reload()
            }
        }.halign(GTK_ALIGN_START).margins(top: 12, bottom: 0, start: 0, end: 0)
        page.add(PreferencesGroup("Make a Key", description: "Only the powers it needs. Read comes with any of them.") {
            name
            scopeRows
            make
        })

        page.add(PreferencesGroup("Claude and Hermes", description: """
        The server is an MCP server at /mcp. Make a key named for it (Admin: it asks you before \
        deleting anything), then in Claude Code: claude mcp add --transport http music \
        <server>/mcp --header "Authorization: Bearer <key>".
        """) {
            ActionRow("Copy the MCP Address") {
                guard let base = link.base else { return }
                gdk_clipboard_set_text(gtk_widget_get_clipboard(list.widget), base.appendingPathComponent("mcp").absoluteString)
            }.chevron()
        })

        reload()
        return SettingsPages.preferencesPage("Server API", page)
    }

    private static func show(_ token: String, named name: String, over widget: Widget) {
        let field = Label(token, "monospace").selectable().wrap()
        Dialogs.alert(
            "Key for “\(name)”",
            body: "Copy it now: it isn't shown again.",
            responses: [("cancel", "Done", ADW_RESPONSE_DEFAULT), ("copy", "Copy", ADW_RESPONSE_SUGGESTED)],
            defaultResponse: "copy", extra: field
        ) { response in
            guard response == "copy" else { return }
            gdk_clipboard_set_text(gtk_widget_get_clipboard(widget.widget), token)
        }
    }

    static func explain(_ scope: String) -> String {
        switch scope {
        case "read": return "See the library, devices, history and stats"
        case "play": return "Control playback on your devices"
        case "library": return "Likes, ratings and playlists"
        case "get": return "Get music from Soulseek, find lyrics"
        default: return "Everything, deleting included"
        }
    }

    private static func relative(_ seconds: Double) -> String {
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .full
        return formatter.localizedString(for: Date(timeIntervalSince1970: seconds), relativeTo: .now)
    }

    static var summary: String {
        switch ServerLink.shared.status {
        case .linked: return ServerLink.shared.isAdmin ? "Linked" : "Linked, can't make keys"
        case .linking: return "Linking…"
        case .off: return "Off"
        case .unavailable: return "Unavailable"
        }
    }
}
