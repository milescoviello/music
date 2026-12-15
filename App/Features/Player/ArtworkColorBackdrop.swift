import CoreImage
import SwiftUI

/// The Flat and Smooth player backgrounds: the artwork's average colour, darkened enough
/// for white text, either as it is or as a gradient into black.
struct ArtworkColorBackdrop: View {
    @Environment(ArtworkStore.self) private var artwork

    let coverArt: String?
    let isGradient: Bool

    @State private var color: Color = Color(white: 0.12)

    var body: some View {
        Group {
            if isGradient {
                LinearGradient(colors: [color, color.opacity(0.55), .black], startPoint: .top, endPoint: .bottom)
            } else {
                color
            }
        }
        .animation(.easeInOut(duration: 0.6), value: color)
        .task(id: coverArt) {
            // A song with no cover, or none here offline, goes back to the plain dark: it
            // kept the colour of the cover before.
            guard let image = await artwork.image(for: coverArt, size: .thumb) else {
                if !Task.isCancelled { color = Color(white: 0.12) }
                return
            }
            // Off the main thread: it makes a Core Image context and renders with it, once
            // per track, and on the main thread that landed just as the new track's screen
            // was being drawn.
            let average = await Task.detached(priority: .userInitiated) { image.averageColor }.value
            guard !Task.isCancelled else { return }
            color = average ?? Color(white: 0.12)
        }
    }
}

private extension UIImage {
    /// The mean colour, darkened to at most 45 % brightness so white text always reads.
    var averageColor: Color? {
        guard let input = CIImage(image: self) else { return nil }
        let extent = CIVector(x: input.extent.origin.x, y: input.extent.origin.y,
                              z: input.extent.size.width, w: input.extent.size.height)
        guard let filter = CIFilter(name: "CIAreaAverage", parameters: [kCIInputImageKey: input, kCIInputExtentKey: extent]),
              let output = filter.outputImage
        else { return nil }

        var pixel = [UInt8](repeating: 0, count: 4)
        CIContext(options: [.workingColorSpace: NSNull()]).render(
            output, toBitmap: &pixel, rowBytes: 4,
            bounds: CGRect(x: 0, y: 0, width: 1, height: 1), format: .RGBA8, colorSpace: nil
        )
        var hue: CGFloat = 0, saturation: CGFloat = 0, brightness: CGFloat = 0, alpha: CGFloat = 0
        UIColor(red: CGFloat(pixel[0]) / 255, green: CGFloat(pixel[1]) / 255, blue: CGFloat(pixel[2]) / 255, alpha: 1)
            .getHue(&hue, saturation: &saturation, brightness: &brightness, alpha: &alpha)
        return Color(hue: Double(hue), saturation: Double(saturation), brightness: Double(min(brightness, 0.45)))
    }
}
