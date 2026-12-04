import CGtk
import Foundation

/// Settings → Remote Control: whether phones may control this computer, what they see it
/// called, and which ones are paired.
@MainActor
enum RemoteControlPage {
    static func make(_ env: Env) -> NavigationPage {
        let remote = RemoteControlServer.shared
        let page = PreferencesPage()

        let enabled = SwitchRow("Allow Control from Other Devices", isOn: remote.isEnabled) { remote.isEnabled = $0 }
        let name = EntryRow("Name", text: remote.name).onApply { text in
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { remote.name = String(trimmed.prefix(60)) }
        }
        let address = ActionRow("Address")
        let addressValue = Label("", "dim").selectable()
        address.suffix(addressValue)
        let connected = ActionRow("Connected Now")
        let connectedValue = Label("", "dim")
        connected.suffix(connectedValue)
        page.add(PreferencesGroup("Devices", description: """
        Your iPhone and computers signed in to this account work as one: press play on any of \
        them to carry on from the one that was playing (it asks first if one still is), or \
        choose Play On in the player to play on another. Nothing to pair. They find each other \
        on this network, over Tailscale, or through the home server when it answers, and \
        without it too.
        """) {
            enabled
            name
            address
            connected
        })
        page.add(linkGroup(env))
        address.observe {
            name.isSensitive = remote.isEnabled
            guard let port = remote.port else {
                addressValue.text = remote.isEnabled ? "Not listening" : "Off"
                return
            }
            let addresses = HTTPServer.localAddresses()
            addressValue.text = addresses.isEmpty ? "Port \(port)" : addresses.map { "\($0):\(port)" }.joined(separator: ", ")
        }
        connected.observe {
            let count = remote.listenerCount
            connectedValue.text = count == 0 ? "None" : count == 1 ? "1 phone" : "\(count) phones"
        }

        page.add(qrGroup(remote))

        let paired = PreferencesGroup("Paired Devices", description: "Devices paired with a code, from before, or signed in as someone else. A device forgotten here has to pair again.")
        let list = ListBox()
        paired.add(list)
        page.add(paired)
        list.observe {
            // A row rather than the list's placeholder, which `removeAll` takes away too.
            list.removeAll()
            if remote.devices.isEmpty {
                list.append(ActionRow("None", subtitle: "Your own devices need no pairing."))
            }
            for device in remote.devices {
                let row = ActionRow(device.name, subtitle: subtitle(for: device))
                row.suffix(Button("Forget", "flat") {
                    remote.forget(device)
                }.valign(GTK_ALIGN_CENTER))
                list.append(row)
            }
        }

        return SettingsPages.preferencesPage("Remote Control", page)
    }

    /// The pairing link as a QR code, for the iPhone's camera: scanning it pairs the two
    /// both ways, with nothing to type.
    private static func qrGroup(_ remote: RemoteControlServer) -> PreferencesGroup {
        final class Shown { var code: QRCode? }
        let shown = Shown()
        let area = DrawingArea(width: 232, height: 232) { cairo, width, height in
            guard let code = shown.code else { return }
            // White behind, with the four-module margin the standard asks for.
            let modules = Double(code.size + 8)
            let scale = floor(min(width, height) / modules)
            let side = scale * modules
            let left = floor((width - side) / 2)
            let top = floor((height - side) / 2)
            cairo.color(red: 1, green: 1, blue: 1)
            cairo.rectangle(left, top, side, side)
            cairo.fill()
            cairo.color(red: 0, green: 0, blue: 0)
            for y in 0..<code.size {
                for x in 0..<code.size where code.isDark(x: x, y: y) {
                    cairo.rectangle(left + Double(x + 4) * scale, top + Double(y + 4) * scale, scale, scale)
                }
            }
            cairo.fill()
        }
        area.halign(GTK_ALIGN_CENTER).margin(vertical: 12)
        let caption = Label("", "dim", "caption").xalign(0.5).wrap()
        let group = PreferencesGroup("Pair Someone Else's iPhone", description: """
        Only for an iPhone signed in to another account: point its camera at this code and tap \
        the link it shows. That pairs them both ways at once.
        """) {
            area
            caption
        }
        area.observe {
            // Again after each pairing, which uses the code up.
            _ = remote.devices.count
            let link = remote.isEnabled ? remote.pairingLink() : nil
            shown.code = link.flatMap { QRCode($0.url.absoluteString, correction: .low) }
            caption.text = link == nil
                ? "Turn on Allow Control from Other Devices to pair."
                : "The code works for ten minutes. Come back to this page for a new one."
            area.redraw()
        }
        return group
    }

    /// The home server: whether this computer is linked to it, and every device it knows.
    private static func linkGroup(_ env: Env) -> PreferencesGroup {
        let link = ServerLink.shared
        let status = ActionRow("Home Server")
        let statusValue = Label("", "dim")
        status.suffix(statusValue)
        let list = ListBox()
        let group = PreferencesGroup("Through the Home Server", description: """
        Linked to the music server's companion service, this computer can be reached from any \
        network that reaches home, and integrations (Home Assistant, Shortcuts, Claude) can see \
        and control what plays here.
        """) {
            status
            list
        }
        status.observe {
            switch link.status {
            case .off: statusValue.text = "Off"
            case .linking: statusValue.text = "Linking…"
            case .linked: statusValue.text = "Linked"
            case .unavailable(let why): statusValue.text = why
            }
        }
        list.observe {
            list.removeAll()
            let devices = link.devices
            if devices.isEmpty {
                list.append(ActionRow("No other devices yet", subtitle: "Each one appears once its app has linked."))
            }
            for device in devices {
                var bits = [device.online ? "linked now" : "not linked"]
                if device.playing == true { bits.append("playing") }
                if let kind = device.kind { bits.insert(kind == "ios" ? "iPhone" : kind == "linux" ? "computer" : kind, at: 0) }
                list.append(ActionRow(device.name, subtitle: bits.joined(separator: " · ")))
            }
        }
        return group
    }

    private static func subtitle(for device: RemoteControlServer.Device) -> String {
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .full
        let paired = "Paired \(formatter.localizedString(for: device.pairedAt, relativeTo: .now))"
        guard let seen = device.lastSeenAt else { return paired }
        return "\(paired) · last used \(formatter.localizedString(for: seen, relativeTo: .now))"
    }

    /// What the settings list says about it.
    static var summary: String {
        let remote = RemoteControlServer.shared
        guard remote.isEnabled else { return "Off" }
        let others = ServerLink.shared.devices.filter(\.online).count
        if ServerLink.shared.status == .linked { return others == 1 ? "Linked · 1 other device" : "Linked · \(others) other devices" }
        if remote.listenerCount > 0 { return remote.listenerCount == 1 ? "1 phone connected" : "\(remote.listenerCount) phones connected" }
        let count = remote.devices.count
        return count == 0 ? "On" : count == 1 ? "1 phone paired" : "\(count) phones paired"
    }
}

/// The code a phone asking to pair must type in, shown in the window and as a
/// notification, since the computer may be across the room behind other windows.
@MainActor
enum RemotePairingPrompt {
    private static var dialog: OpaquePointer?
    private static let notificationID = "remote-pairing"

    static func install() {
        RemoteControlServer.shared.onPairing = { show($0) }
        RemoteControlServer.shared.onPaired = { paired($0) }
    }

    /// Someone scanned the QR code: said, since there was nothing to type here.
    private static func paired(_ device: String) {
        guard let application = Desktop.application else { return }
        let notification = g_notification_new("Paired with \(device)")!
        g_notification_set_body(notification, "Press play on either one to carry on from the other.")
        g_application_send_notification(application.cast(), "remote-paired", notification)
        g_object_unref(notification.cast())
    }

    private static func show(_ pairing: RemoteControlServer.Pairing?) {
        if let dialog {
            // Forgotten first, so its response is not taken for a refusal of the next one.
            self.dialog = nil
            adw_dialog_close(dialog.cast())
        }
        if let application = Desktop.application {
            g_application_withdraw_notification(application.cast(), notificationID)
        }
        guard let pairing else { return }

        let code = "\(pairing.code.prefix(3)) \(pairing.code.suffix(3))"
        let created = adw_alert_dialog_new(
            "Pair with \(pairing.device)?",
            "Type this code on \(pairing.device) to let it control the music here."
        )!
        let dialog = OpaquePointer(created)
        adw_alert_dialog_add_response(created.cast(), "cancel", "Don’t Allow")
        adw_alert_dialog_set_close_response(created.cast(), "cancel")
        adw_alert_dialog_set_extra_child(created.cast(), Label(code, "title-1", "numeric").xalign(0.5).widget)
        Signal.connect(created, "response", pointer: { _ in
            // Closed by the person, rather than by the pairing finishing or being replaced.
            guard self.dialog == dialog else { return }
            self.dialog = nil
            RemoteControlServer.shared.cancelPairing()
        })
        self.dialog = dialog
        adw_dialog_present(created.cast(), Desktop.window)

        if let application = Desktop.application {
            let notification = g_notification_new("Pair with \(pairing.device)")!
            g_notification_set_body(notification, "Type \(code) on \(pairing.device) to let it control the music here.")
            g_notification_set_priority(notification, G_NOTIFICATION_PRIORITY_HIGH)
            g_application_send_notification(application.cast(), notificationID, notification)
            g_object_unref(notification.cast())
        }
    }
}
