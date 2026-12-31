import AVFoundation
import Foundation
import Network
import UniformTypeIdentifiers

@MainActor
final class TestFilm {
    private(set) var asked: [String] = []
    private let files: [String: Data]
    private let listener: NWListener

    var address: URL {
        get throws {
            guard let port = listener.port, let url = URL(string: "http://127.0.0.1:\(port.rawValue)") else {
                throw URLError(.badURL)
            }
            return url
        }
    }

    init(seconds: Int) async throws {
        files = try await Self.make(seconds: seconds)
        listener = try NWListener(using: .tcp, on: .any)
        listener.newConnectionHandler = { [weak self] connection in
            connection.start(queue: .main)
            MainActor.assumeIsolated { self?.answer(connection, heard: Data()) }
        }
        listener.start(queue: .main)
        while listener.port == nil || listener.port == .any { try await Task.sleep(for: .milliseconds(10)) }
    }

    func stop() { listener.cancel() }

    private func answer(_ connection: NWConnection, heard: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] data, _, isOver, _ in
            MainActor.assumeIsolated {
                guard let self, let data, !isOver else { return connection.cancel() }
                let request = heard + data
                guard let end = request.range(of: Data("\r\n\r\n".utf8)) else {
                    return self.answer(connection, heard: request)
                }
                let line = String(decoding: request[..<end.lowerBound], as: UTF8.self).split(separator: " ")
                let path = line.count > 1 ? String(line[1]) : ""
                self.asked.append(path)
                let name = path.split(separator: "?")[0].split(separator: "/").last.map(String.init) ?? ""
                let file = self.files[name]
                let head = "HTTP/1.1 \(file == nil ? "404 Not Found" : "200 OK")\r\nContent-Type: \(Self.kind(of: name))\r\n"
                    + "Content-Length: \(file?.count ?? 0)\r\nConnection: close\r\n\r\n"
                connection.send(content: Data(head.utf8) + (file ?? Data()), completion: .contentProcessed { _ in connection.cancel() })
            }
        }
    }

    private static func kind(of name: String) -> String {
        name.hasSuffix("m3u8") ? "application/vnd.apple.mpegurl" : "video/mp4"
    }

    private static func make(seconds: Int) async throws -> [String: Data] {
        let segments = Segments()
        let writer = AVAssetWriter(contentType: .mpeg4Movie)
        writer.outputFileTypeProfile = .mpeg4AppleHLS
        writer.preferredOutputSegmentInterval = CMTime(seconds: 4, preferredTimescale: 600)
        writer.initialSegmentStartTime = .zero
        writer.delegate = segments
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 320, AVVideoHeightKey: 180,
        ])
        let pixels = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: 320, kCVPixelBufferHeightKey as String: 180,
        ])
        writer.add(input)
        guard writer.startWriting() else { throw writer.error ?? URLError(.cannotCreateFile) }
        writer.startSession(atSourceTime: .zero)
        let framesPerSecond = 10
        for frame in 0 ..< seconds * framesPerSecond {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(2)) }
            var picture: CVPixelBuffer?
            guard let pool = pixels.pixelBufferPool,
                  CVPixelBufferPoolCreatePixelBuffer(nil, pool, &picture) == kCVReturnSuccess, let picture,
                  pixels.append(picture, withPresentationTime: CMTime(value: CMTimeValue(frame), timescale: CMTimeScale(framesPerSecond)))
            else { throw writer.error ?? URLError(.cannotWriteToFile) }
        }
        input.markAsFinished()
        await writer.finishWriting()
        guard writer.status == .completed else { throw writer.error ?? URLError(.cannotWriteToFile) }
        return segments.files()
    }
}

private final class Segments: NSObject, AVAssetWriterDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var start = Data()
    private var parts: [(data: Data, seconds: Double)] = []

    func assetWriter(
        _ writer: AVAssetWriter,
        didOutputSegmentData data: Data,
        segmentType: AVAssetSegmentType,
        segmentReport: AVAssetSegmentReport?
    ) {
        lock.withLock {
            if segmentType == .initialization {
                start = data
            } else {
                parts.append((data, segmentReport?.trackReports.first?.duration.seconds ?? 4))
            }
        }
    }

    func files() -> [String: Data] {
        lock.withLock {
            var list = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:6\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MAP:URI=\"start.mp4\"\n"
            var files = ["start.mp4": start]
            for (number, part) in parts.enumerated() {
                list += "#EXTINF:\(part.seconds),\n\(number).m4s\n"
                files["\(number).m4s"] = part.data
            }
            files["master.m3u8"] = Data((list + "#EXT-X-ENDLIST\n").utf8)
            return files
        }
    }
}
