import AVFoundation
import MediaPlayer
import SwiftUI
import UIKit

struct SkinPlaces: Equatable {
    var menu: CGRect?
    var output: CGRect?
    var close: CGRect?
}

struct FaceView: UIViewRepresentable {
    @Environment(AppState.self) private var appState
    @Environment(ArtworkStore.self) private var artwork
    @Environment(RemotePlayers.self) private var remotes

    enum Worn: Equatable {
        case skin(String)
        case classic(String, playlist: Bool)
    }

    let worn: Worn
    var coverSize: ArtworkStore.Size = .full
    var isTouchable = true
    var insets = EdgeInsets()
    var onLeave: () -> Void = {}
    var onShow: (PlayerMode) -> Void = { _ in }
    var onPlaces: (SkinPlaces) -> Void = { _ in }

    func makeUIView(context: Context) -> FaceCanvas {
        let canvas = FaceCanvas(appState: appState, artwork: artwork, remotes: remotes, coverSize: coverSize)
        if isTouchable { canvas.takeTouches() }
        tell(canvas)
        canvas.show(worn)
        return canvas
    }

    private func tell(_ canvas: FaceCanvas) {
        canvas.insets = insets
        canvas.onLeave = onLeave
        canvas.onShow = onShow
        canvas.onPlaces = onPlaces
    }

    func updateUIView(_ canvas: FaceCanvas, context: Context) {
        tell(canvas)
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

    var insets = EdgeInsets()
    var onLeave: () -> Void = {}
    var onShow: (PlayerMode) -> Void = { _ in }
    var onPlaces: (SkinPlaces) -> Void = { _ in }

    private let appState: AppState
    private let artwork: ArtworkStore
    private let remotes: RemotePlayers
    private let coverSize: ArtworkStore.Size
    private let painter = FacePainter()
    private let parts = CALayer()
    private let volume = SystemVolume()

    private var player: RustPlaybackController { appState.player }
    private var worn: FaceView.Worn?
    private var face: PlayerFace?
    private var cover: String?
    private var coverTask: Task<Void, Never>?
    private var isPainting = false
    private var places = SkinPlaces()
    private var pieces: [FacePiece] = []
    private var pictures: [UInt64: CGImage] = [:]
    private var link: CADisplayLink?
    private var lastFrame: CFTimeInterval?
    private var stillSince: CFTimeInterval?

    init(appState: AppState, artwork: ArtworkStore, remotes: RemotePlayers, coverSize: ArtworkStore.Size) {
        self.appState = appState
        self.artwork = artwork
        self.remotes = remotes
        self.coverSize = coverSize
        super.init(frame: .zero)
        layer.masksToBounds = true
        layer.addSublayer(parts)
        isUserInteractionEnabled = false
    }

    func takeTouches() {
        isUserInteractionEnabled = true
        addSubview(volume.view)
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
            volume: remotes.session?.volume ?? volume.level
        )
    }

    private var pixelsAPoint: CGFloat { window?.screen.scale ?? 2 }

    fileprivate func frame(at time: CFTimeInterval) {
        guard let face, !isPainting, bounds.width > 0, bounds.height > 0 else { return }
        let scale = pixelsAPoint
        let space = FaceSpace(
            width: UInt32(bounds.width * scale),
            height: UInt32(bounds.height * scale),
            above: UInt32(insets.top * scale),
            below: UInt32(insets.bottom * scale)
        )
        let seconds = lastFrame.map { time - $0 } ?? 0
        lastFrame = time
        isPainting = true
        Task { [painter, now] in
            let painted = await painter.paint(face, now: now, after: seconds, in: space)
            isPainting = false
            guard face === self.face else { return }
            finish(painted, at: time, scale: scale)
        }
    }

    private func finish(_ painted: FacePainter.Painted, at time: CFTimeInterval, scale: CGFloat) {
        let shown = painted.places(scale: scale)
        if shown != places {
            places = shown
            onPlaces(shown)
        }
        pictures.merge(painted.pictures) { _, new in new }
        let next = painted.pieces
        if next != pieces {
            show(next, scale: scale)
            stillSince = nil
        } else if player.isPlaying {
            stillSince = nil
        } else if let stillSince {
            if time - stillSince > Self.stillFor { stop() }
        } else {
            stillSince = time
        }
    }

    private func show(_ next: [FacePiece], scale: CGFloat) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        let kept = Set(next.map(\.key))
        pictures = pictures.filter { kept.contains($0.key) }
        var layers = parts.sublayers ?? []
        while layers.count < next.count {
            let added = CALayer()
            added.anchorPoint = .zero
            parts.addSublayer(added)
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

    private func pixel(at point: CGPoint) -> (x: Float, y: Float) {
        (Float(point.x * pixelsAPoint), Float(point.y * pixelsAPoint))
    }

    func gestureRecognizer(_: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard let face else { return false }
        let at = pixel(at: touch.location(in: self))
        return face.canTouch(now: now, x: at.x, y: at.y)
    }

    @objc private func touched(_ press: UILongPressGestureRecognizer) {
        guard let face else { return }
        let phase: FaceTouch
        switch press.state {
        case .began: phase = .began
        case .changed: phase = .moved
        case .ended: phase = .ended
        case .cancelled, .failed: phase = .cancelled
        default: return
        }
        let at = pixel(at: press.location(in: self))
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
        case .volume(let level): turn(to: level)
        case .playAt(let index): player.jump(toOrderIndex: Int(index))
        case .equalizer: appState.audio.equalizer.toggle()
        case .leave: onLeave()
        case .queue: onShow(.queue)
        case .lyrics: onShow(.lyrics)
        case .menu, .output: break
        }
    }

    private func turn(to level: Double) {
        if let session = remotes.session {
            session.setVolume(level)
        } else {
            volume.level = level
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

/// A skin's first picture takes a tenth of a second and more, which on the main thread would hold up the player
/// as it slides in.
private actor FacePainter {
    struct Painted: @unchecked Sendable {
        let pieces: [FacePiece]
        let pictures: [UInt64: CGImage]
        let menu: FaceRect?
        let output: FaceRect?
        let close: FaceRect?

        func places(scale: CGFloat) -> SkinPlaces {
            func points(_ place: FaceRect?) -> CGRect? {
                place.map {
                    CGRect(
                        x: CGFloat($0.x) / scale, y: CGFloat($0.y) / scale,
                        width: CGFloat($0.width) / scale, height: CGFloat($0.height) / scale
                    )
                }
            }
            return SkinPlaces(menu: points(menu), output: points(output), close: points(close))
        }
    }

    private let letters = SystemLettering()
    private var known: Set<UInt64> = []

    func paint(_ face: PlayerFace, now: FaceNow, after seconds: Double, in space: FaceSpace) -> Painted {
        let pieces = face.pieces(now: now, secondsSinceLast: seconds, space: space, letters: letters)
        let keys = Set(pieces.map(\.key))
        var pictures: [UInt64: CGImage] = [:]
        for key in keys.subtracting(known) {
            pictures[key] = face.picture(key: key).flatMap(CGImage.make)
        }
        known = keys
        return Painted(
            pieces: pieces,
            pictures: pictures,
            menu: face.placeOf(part: .menu),
            output: face.placeOf(part: .output),
            close: face.placeOf(part: .close)
        )
    }
}

/// iOS lets an app set the volume only by its own slider, which has to be on the screen to work.
@MainActor
private final class SystemVolume {
    let view = MPVolumeView(frame: CGRect(x: -200, y: -200, width: 100, height: 30))

    init() {
        view.isUserInteractionEnabled = false
        view.accessibilityElementsHidden = true
    }

    private var slider: UISlider? {
        view.subviews.lazy.compactMap { $0 as? UISlider }.first
    }

    var level: Double {
        get { Double(slider?.value ?? AVAudioSession.sharedInstance().outputVolume) }
        set {
            slider?.value = Float(newValue)
            slider?.sendActions(for: .valueChanged)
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
