import SwiftUI
import UIKit

struct FaceView: UIViewRepresentable {
    @Environment(AppState.self) private var appState
    @Environment(ArtworkStore.self) private var artwork

    enum Worn: Equatable {
        case skin(String)
        case classic(String, playlist: Bool)
    }

    let worn: Worn
    var coverSize: ArtworkStore.Size = .full
    var isTouchable = true
    var onLeave: () -> Void = {}

    func makeUIView(context: Context) -> FaceCanvas {
        let canvas = FaceCanvas(appState: appState, artwork: artwork, coverSize: coverSize)
        canvas.isUserInteractionEnabled = isTouchable
        canvas.onLeave = onLeave
        canvas.show(worn)
        return canvas
    }

    func updateUIView(_ canvas: FaceCanvas, context: Context) {
        canvas.onLeave = onLeave
        canvas.show(worn)
        canvas.follow(cover: appState.player.currentSong?.coverArt)
        canvas.run(isPlaying: appState.player.isPlaying)
    }

    static func dismantleUIView(_ canvas: FaceCanvas, coordinator: ()) {
        canvas.stop()
    }
}

final class FaceCanvas: UIView, UIGestureRecognizerDelegate {
    /// Long enough for a record to run down and a needle to fall; nothing is drawn after that.
    private static let stillFor: CFTimeInterval = 2

    var onLeave: () -> Void = {}

    private let appState: AppState
    private let artwork: ArtworkStore
    private let coverSize: ArtworkStore.Size
    private let letters = SystemLettering()

    private var player: RustPlaybackController { appState.player }
    private var worn: FaceView.Worn?
    private var face: PlayerFace?
    private var cover: String?
    private var coverTask: Task<Void, Never>?
    private var pieces: [FacePiece] = []
    private var pictures: [UInt64: CGImage] = [:]
    private var link: CADisplayLink?
    private var lastFrame: CFTimeInterval?
    private var stillSince: CFTimeInterval?

    init(appState: AppState, artwork: ArtworkStore, coverSize: ArtworkStore.Size) {
        self.appState = appState
        self.artwork = artwork
        self.coverSize = coverSize
        super.init(frame: .zero)
        layer.masksToBounds = true
        // Down at once, and told of every move: it also keeps the player's own pull to close out of a
        // drag that began on something of the skin's.
        let touches = UILongPressGestureRecognizer(target: self, action: #selector(touched))
        touches.minimumPressDuration = 0
        touches.allowableMovement = .greatestFiniteMagnitude
        touches.delegate = self
        addGestureRecognizer(touches)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { stop() } else { run() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        run()
    }

    func show(_ worn: FaceView.Worn) {
        guard worn != self.worn else { return }
        self.worn = worn
        do {
            face = switch worn {
            case .skin(let id): try openSkin(id: id)
            case .classic(let id, let playlist): try openClassicSkin(id: id, showsPlaylist: playlist)
            }
        } catch {
            face = nil
            Task { await Diagnostics.shared.record("skins", "a skin could not be opened: \(error)") }
        }
        cover = nil
        follow(cover: player.currentSong?.coverArt)
        run()
    }

    func follow(cover id: String?) {
        guard let face, id != cover || id == nil else { return }
        cover = id
        coverTask?.cancel()
        coverTask = Task { [artwork, coverSize] in
            let image = await artwork.image(for: id, size: coverSize)
            let pixels = await Task.detached { ClipCover(image) }.value
            guard !Task.isCancelled else { return }
            face.setCover(cover: pixels)
            self.run()
        }
    }

    func run(isPlaying: Bool? = nil) {
        stillSince = nil
        guard link == nil, window != nil, face != nil else { return }
        lastFrame = nil
        let link = CADisplayLink(target: Ticker(self), selector: #selector(Ticker.tick))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 30, maximum: 60, preferred: 60)
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    func stop() {
        link?.invalidate()
        link = nil
    }

    private var now: FaceNow {
        FaceNow(
            title: player.currentSong?.title ?? "",
            artist: player.currentSong?.artist ?? "",
            album: player.currentSong?.album ?? "",
            elapsed: min(player.elapsedNow, player.duration),
            duration: player.duration,
            isPlaying: player.isPlaying,
            volume: getVolume()
        )
    }

    fileprivate func frame(at time: CFTimeInterval) {
        guard let face, bounds.width > 0, bounds.height > 0 else { return }
        let scale = window?.screen.scale ?? 2
        let next = face.pieces(
            now: now,
            secondsSinceLast: lastFrame.map { time - $0 } ?? 0,
            canvasWidth: UInt32(bounds.width * scale),
            canvasHeight: UInt32(bounds.height * scale),
            letters: letters
        )
        lastFrame = time
        if next != pieces {
            show(next, of: face, scale: scale)
            stillSince = nil
        } else if player.isPlaying {
            stillSince = nil
        } else if let stillSince {
            if time - stillSince > Self.stillFor { stop() }
        } else {
            stillSince = time
        }
    }

    private func show(_ next: [FacePiece], of face: PlayerFace, scale: CGFloat) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        let kept = Set(next.map(\.key))
        pictures = pictures.filter { kept.contains($0.key) }
        for piece in next where pictures[piece.key] == nil {
            pictures[piece.key] = face.picture(key: piece.key).flatMap(CGImage.make)
        }
        var layers = layer.sublayers ?? []
        while layers.count < next.count {
            let added = CALayer()
            added.anchorPoint = .zero
            layer.addSublayer(added)
            layers.append(added)
        }
        for (index, shown) in layers.enumerated() {
            guard index < next.count, let picture = pictures[next[index].key] else {
                shown.contents = nil
                continue
            }
            let piece = next[index]
            if index >= pieces.count || pieces[index].key != piece.key {
                shown.contents = picture
                shown.bounds = CGRect(x: 0, y: 0, width: picture.width, height: picture.height)
            }
            shown.opacity = piece.opacity
            shown.magnificationFilter = piece.isPixelArt ? .nearest : .linear
            shown.setAffineTransform(CGAffineTransform(
                a: CGFloat(piece.xx) / scale,
                b: CGFloat(piece.yx) / scale,
                c: CGFloat(piece.xy) / scale,
                d: CGFloat(piece.yy) / scale,
                tx: CGFloat(piece.x) / scale,
                ty: CGFloat(piece.y) / scale
            ))
        }
        pieces = next
    }

    private func place(of point: CGPoint, on face: PlayerFace) -> (x: Float, y: Float) {
        let (width, height) = (CGFloat(face.width()), CGFloat(face.height()))
        let scale = min(bounds.width / width, bounds.height / height)
        let left = (bounds.width - width * scale) / 2
        let top = (bounds.height - height * scale) / 2
        return (Float((point.x - left) / scale), Float((point.y - top) / scale))
    }

    func gestureRecognizer(_: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard let face else { return false }
        let at = place(of: touch.location(in: self), on: face)
        return face.canTouch(now: now, x: at.x, y: at.y)
    }

    @objc private func touched(_ press: UILongPressGestureRecognizer) {
        guard let face else { return }
        let phase: FaceTouch
        switch press.state {
        case .began: phase = .began
        case .changed: phase = .moved
        case .ended, .cancelled, .failed: phase = .ended
        default: return
        }
        let at = place(of: press.location(in: self), on: face)
        if let action = face.touch(now: now, x: at.x, y: at.y, touch: phase) {
            act(action)
        }
        run()
    }

    private func act(_ action: FaceAction) {
        switch action {
        case .playPause: player.togglePlayPause()
        case .play: player.play()
        case .pause: player.pause()
        case .next: player.next()
        case .previous: player.previous()
        case .shuffle: player.toggleShuffle()
        case .repeat: player.cycleRepeat()
        case .seek(let position): player.seek(to: position * player.duration)
        case .volume(let level): setVolume(level: level)
        case .playAt(let index): player.jump(toOrderIndex: Int(index))
        case .equalizer: appState.audio.equalizer.toggle()
        case .leave: onLeave()
        }
    }

    /// A display link keeps what it calls alive, and would keep the canvas for good.
    private final class Ticker {
        private weak var canvas: FaceCanvas?

        init(_ canvas: FaceCanvas) {
            self.canvas = canvas
        }

        @MainActor @objc func tick(_ link: CADisplayLink) {
            guard let canvas else { return link.invalidate() }
            canvas.frame(at: link.timestamp)
        }
    }
}

private extension CGImage {
    static func make(_ picture: FacePicture) -> CGImage? {
        guard let bytes = CGDataProvider(data: picture.premultipliedRgba as CFData) else { return nil }
        let (width, height) = (Int(picture.width), Int(picture.height))
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: bytes, decode: nil, shouldInterpolate: true, intent: .defaultIntent
        )
    }
}
