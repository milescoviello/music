import AVKit
import MediaPlayer
import SwiftUI

/// The system volume slider.
///
/// `MPVolumeView` rather than a slider of my own, because **system volume cannot be
/// set programmatically** — `AVAudioSession.outputVolume` is read-only, and the
/// private setter is a rejection. This is the only sanctioned way for an app to put a
/// working volume control on its own player screen, and it comes with the right
/// behaviour for free: it tracks the hardware buttons, shows the routing state, and
/// turns into an AirPlay-aware control when output is remote.
struct SystemVolumeSlider: UIViewRepresentable {
    /// Read where the slider is made, so a new song's accent reaches it: read only inside
    /// `makeUIView`, it kept the first song's colour for as long as the player was open.
    var tint = Color.appTint

    func makeUIView(context: Context) -> MPVolumeView {
        let view = MPVolumeView()
        // The route button lives beside the mode switcher instead, where it can be
        // sized and tinted to match the other controls.
        view.showsRouteButton = false
        view.showsVolumeSlider = true
        apply(tint, to: view)
        return view
    }

    func updateUIView(_ view: MPVolumeView, context: Context) {
        apply(tint, to: view)
    }

    private func apply(_ tint: Color, to view: MPVolumeView) {
        let color = UIColor(tint)
        view.tintColor = color
        // The slider inside takes the tint when it is first drawn; set on it directly too,
        // so a change shows straight away.
        for case let slider as UISlider in view.subviews {
            slider.minimumTrackTintColor = color
        }
    }

    /// Without this the view reports its intrinsic size and the slider ends up
    /// vertically centred in far too much space.
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: MPVolumeView, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 200, height: 28)
    }
}

/// AirPlay and Bluetooth output picker. Shows the system route sheet, and its icon
/// changes on its own when a remote route is active.
struct AudioRoutePicker: UIViewRepresentable {
    /// The colour while a route is in use: as with the volume slider, read here so it
    /// follows the song.
    var activeTint = Color.appTint

    func makeUIView(context: Context) -> AVRoutePickerView {
        let view = AVRoutePickerView()
        view.tintColor = UIColor(Color.white.opacity(0.6))
        view.activeTintColor = UIColor(activeTint)
        // The default behaviour also offers to mirror the whole screen, which is never
        // what someone wants from a music player.
        view.prioritizesVideoDevices = false
        return view
    }

    func updateUIView(_ view: AVRoutePickerView, context: Context) {
        view.activeTintColor = UIColor(activeTint)
    }

    /// Without this the view reports no intrinsic size and expands to fill whatever it
    /// is given — which is how it ended up rendering many times larger than the icons
    /// beside it. The glyph is drawn to the view's bounds, so the bounds *are* the icon
    /// size, and this matches the `.title3` symbols it sits next to.
    func sizeThatFits(
        _ proposal: ProposedViewSize,
        uiView: AVRoutePickerView,
        context: Context
    ) -> CGSize? {
        CGSize(width: 22, height: 22)
    }
}
