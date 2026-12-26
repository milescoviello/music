import SwiftUI

/// Rotation lock holds here as everywhere: it is iOS that turns the screen.
struct ClassicWhenSideways: ViewModifier {
    @Environment(\.verticalSizeClass) private var height
    @AppStorage(PlayerSkin.classicSidewaysKey) private var isOn = true

    let isPlaying: Bool

    @State private var wasClosed = false

    private var isAllowed: Bool { isOn && isPlaying && !wasClosed }

    func body(content: Content) -> some View {
        content
            .overlay {
                if isAllowed, height == .compact {
                    ClassicView(onLeave: { wasClosed = true })
                        .transition(.opacity)
                }
            }
            .onAppear {
                UIDevice.current.beginGeneratingDeviceOrientationNotifications()
                VideoOrientation.allowLandscape(isAllowed, for: .classicMode)
            }
            .onDisappear {
                VideoOrientation.allowLandscape(false, for: .classicMode)
                UIDevice.current.endGeneratingDeviceOrientationNotifications()
            }
            .onChange(of: isAllowed) { _, isAllowed in
                VideoOrientation.allowLandscape(isAllowed, for: .classicMode)
            }
            .onReceive(NotificationCenter.default.publisher(for: UIDevice.orientationDidChangeNotification)) { _ in
                if UIDevice.current.orientation.isPortrait { wasClosed = false }
            }
    }
}

struct ClassicView: View {
    @AppStorage(PlayerSkin.classicKey) private var skin = PlayerSkin.plainClassic

    let onLeave: () -> Void

    var body: some View {
        FaceView(worn: .classic(skin, playlist: false), coverSize: .thumb, onLeave: onLeave)
            .padding(8)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color.black.ignoresSafeArea())
            .persistentSystemOverlays(.hidden)
            .statusBarHidden()
    }
}
