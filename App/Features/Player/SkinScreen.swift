import AVKit
import SwiftUI

struct SkinScreen<MenuItems: View>: View {
    let skin: String
    let insets: EdgeInsets
    let onLeave: () -> Void
    let onShow: (PlayerMode) -> Void
    let onHold: () -> Void
    @ViewBuilder let menuItems: () -> MenuItems

    @State private var places = SkinPlaces()

    var body: some View {
        ZStack(alignment: .topLeading) {
            FaceView(worn: .skin(skin), insets: insets, onLeave: onLeave, onShow: onShow, onPlaces: { places = $0 })
                .contentShape(Rectangle())
                .onLongPressGesture(perform: onHold)
            if let close = places.close {
                Button(action: onLeave) { Color.clear.contentShape(Rectangle()) }
                    .accessibilityLabel("Close player")
                    .laid(over: close, atLeast: CGSize(width: 130, height: Metrics.minimumTouchTarget))
            }
            if let menu = places.menu {
                Menu(content: menuItems) { Color.clear.contentShape(Rectangle()) }
                    .accessibilityLabel("More")
                    .laid(over: menu)
            }
            if let output = places.output {
                UnseenRoutePicker().laid(over: output)
            }
        }
        .overlay(alignment: .top) {
            VStack(spacing: 0) { PlayerStrips() }.padding(.top, insets.top)
        }
    }
}

private extension View {
    func laid(
        over place: CGRect,
        atLeast least: CGSize = CGSize(width: Metrics.minimumTouchTarget, height: Metrics.minimumTouchTarget)
    ) -> some View {
        let (width, height) = (max(place.width, least.width), max(place.height, least.height))
        return frame(width: width, height: height)
            .offset(x: place.midX - width / 2, y: place.midY - height / 2)
    }
}

/// The skin draws the button; only the system's own opens the list of speakers.
private struct UnseenRoutePicker: UIViewRepresentable {
    func makeUIView(context: Context) -> AVRoutePickerView {
        let view = AVRoutePickerView()
        view.tintColor = .clear
        view.activeTintColor = .clear
        view.prioritizesVideoDevices = false
        return view
    }

    func updateUIView(_: AVRoutePickerView, context: Context) {}
}
