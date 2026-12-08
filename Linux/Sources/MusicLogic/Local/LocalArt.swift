import Foundation

/// A cover as RGB pixels, `size` square, for the terminal to draw in half blocks: the
/// window's own artwork cache, scaled down by averaging, so the terminal decodes nothing.
@MainActor
enum LocalArt {
    private static var made: [String: Data] = [:]
    private static var order: [String] = []

    static func pixels(_ app: AppState, coverArt: String, size: Int) async -> Data? {
        let key = "\(coverArt)/\(size)"
        if let saved = made[key] { return saved }
        guard let texture = await app.artwork.image(for: coverArt, size: size > 80 ? .card : .thumb) else { return nil }
        let (bytes, stride) = texture.pixels()
        let width = texture.width, height = texture.height
        guard width > 0, height > 0 else { return nil }
        let data = await Task.detached(priority: .userInitiated) { () -> Data in
            // A square from the middle, as the window's covers fill their frame.
            let side = min(width, height)
            let left = (width - side) / 2, top = (height - side) / 2
            var out = Data(count: size * size * 3)
            out.withUnsafeMutableBytes { raw in
                let target = raw.bindMemory(to: UInt8.self)
                for y in 0..<size {
                    let y0 = top + y * side / size, y1 = max(y0 + 1, top + (y + 1) * side / size)
                    for x in 0..<size {
                        let x0 = left + x * side / size, x1 = max(x0 + 1, left + (x + 1) * side / size)
                        var r = 0, g = 0, b = 0, a = 0, n = 0
                        for sy in y0..<min(y1, height) {
                            let row = sy * stride
                            for sx in x0..<min(x1, width) {
                                let p = row + sx * 4
                                b += Int(bytes[p]); g += Int(bytes[p + 1]); r += Int(bytes[p + 2]); a += Int(bytes[p + 3])
                                n += 1
                            }
                        }
                        let o = (y * size + x) * 3
                        // Premultiplied: unmultiply, so a transparent corner is not black.
                        let alpha = max(1, a / max(1, n))
                        target[o] = UInt8(min(255, r / max(1, n) * 255 / alpha))
                        target[o + 1] = UInt8(min(255, g / max(1, n) * 255 / alpha))
                        target[o + 2] = UInt8(min(255, b / max(1, n) * 255 / alpha))
                    }
                }
            }
            return out
        }.value
        made[key] = data
        order.append(key)
        if order.count > 64 { made[order.removeFirst()] = nil }
        return data
    }
}
