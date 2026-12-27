import AVKit
import MediaPlayer
import SwiftUI

/// `MPVolumeView`, as an app cannot set the system volume itself: `AVAudioSession.outputVolume` is read-only.
struct SystemVolumeSlider: UIViewRepresentable {
    /// Read where the slider is made, so a new song's accent reaches it: read only inside
    /// `makeUIView`, it kept the first song's colour for as long as the player was open.
    var tint = Color.appTint

    func makeUIView(context: Context) -> MPVolumeView {
        let view = MPVolumeView()
        // By name: `showsRouteButton` is deprecated with no other way to leave the button out.
        view.setValue(false, forKey: "showsRouteButton")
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
        // The slider inside takes the view's tint only when it is first drawn.
        for case let slider as UISlider in view.subviews {
            slider.minimumTrackTintColor = color
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: MPVolumeView, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 200, height: 28)
    }
}

struct AudioRoutePicker: UIViewRepresentable {
    var activeTint = Color.appTint

    func makeUIView(context: Context) -> AVRoutePickerView {
        let view = AVRoutePickerView()
        view.tintColor = UIColor(Color.white.opacity(0.6))
        view.activeTintColor = UIColor(activeTint)
        // On, it also offers to mirror the whole screen.
        view.prioritizesVideoDevices = false
        return view
    }

    func updateUIView(_ view: AVRoutePickerView, context: Context) {
        view.activeTintColor = UIColor(activeTint)
    }

    /// The glyph fills the view's bounds, and this matches the `.title3` symbols beside it.
    func sizeThatFits(
        _ proposal: ProposedViewSize,
        uiView: AVRoutePickerView,
        context: Context
    ) -> CGSize? {
        CGSize(width: 22, height: 22)
    }
}
