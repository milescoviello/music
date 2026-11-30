import SwiftUI
import UIKit

/// Whether a folding phone is half open, from iOS 27.1's `UIHingeInteraction`: there is no
/// SwiftUI version of it, so one UIKit view at the root watches and every screen reads this.
/// Always false on a phone that does not fold, and before iOS 27.1.
@MainActor
@Observable
final class HingeState {
    static let shared = HingeState()

    private(set) var isHalfFolded = false

    fileprivate func update(halfFolded: Bool) {
        // Written only when it changes, so a hinge being moved does not redraw every screen
        // reading it at each degree.
        if halfFolded != isHalfFolded { isHalfFolded = halfFolded }
    }
}

/// The unfolded iPhone Duo's sizes, measured on its simulator (11-29): 669 x 951 points
/// upright, 951 x 669 wide. The folded phone is neither, either way up.
enum FoldShape {
    static func isWide(_ size: CGSize) -> Bool {
        size.width >= 700 && size.width > size.height
    }

    static func isUpright(_ size: CGSize) -> Bool {
        size.width >= 600 && size.height >= size.width
    }
}

extension View {
    /// Keeps `isWide` to whether this view is unfolded and wide, gliding from one layout to
    /// the other as the phone is unfolded or folded -- quickly (his call, 11-30) -- but not
    /// as the page first appears, which would slide it in from the phone's layout.
    func tracksFoldWidth(_ isWide: Binding<Bool>) -> some View {
        modifier(FoldWidthTracker(isWide: isWide))
    }
}

private struct FoldWidthTracker: ViewModifier {
    @Binding var isWide: Bool
    @State private var isMeasured = false

    func body(content: Content) -> some View {
        content.onGeometryChange(for: Bool.self) { FoldShape.isWide($0.size) } action: { wide in
            if isMeasured {
                withAnimation(.smooth(duration: 0.3)) { isWide = wide }
            } else {
                isWide = wide
                isMeasured = true
            }
        }
    }
}

/// An album's or a playlist's header in its own column beside the tracks, unfolded and wide:
/// the cover as large as the column leaves once what is under it has its room. Worked out
/// from the column's height and the words' -- left to the stack, the cover kept its ideal
/// size, centred with room to spare (seen on the Duo look, 11-30).
struct WideHeader<Cover: View, Below: View>: View {
    var largestCover: CGFloat = 300
    @ViewBuilder let cover: Cover
    @ViewBuilder let below: Below

    @State private var room: CGFloat = 0
    @State private var belowHeight: CGFloat = 0

    var body: some View {
        let side = max(120, min(largestCover, room - belowHeight - Metrics.headerToContent - 2 * Metrics.gutter))
        VStack(spacing: Metrics.headerToContent) {
            cover
                .frame(width: side, height: side)
            below
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { belowHeight = $0 }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, Metrics.gutter)
        // The space offered, not what is inside: zero minimum.
        .frame(minHeight: 0, maxHeight: .infinity)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { room = $0 }
    }
}

/// The view that carries the interaction: put behind the root once.
struct HingeWatcher: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.isUserInteractionEnabled = false
        if #available(iOS 27.1, *) {
            view.addInteraction(UIHingeInteraction { _, update in
                // No hinge means none reports here any more: as good as open.
                let halfFolded = update.hinge?.status == .partiallyOpen
                MainActor.assumeIsolated {
                    HingeState.shared.update(halfFolded: halfFolded)
                }
            })
        }
        return view
    }

    func updateUIView(_ uiView: UIView, context: Context) {}
}
