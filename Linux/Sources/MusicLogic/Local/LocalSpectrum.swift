import Foundation

/// The live levels as a stream while a terminal shows the spectrum: thirty-two bands from
/// the same tap and transform the window's visualizers read, twenty times a second, only
/// while it is held open and something plays.
@MainActor
enum LocalSpectrum {
    static let bandCount = 32

    static func follow(_ app: AppState, on connection: HTTPConnection) {
        connection.startEvents()
        let fft = VisualizerFFT()
        // The ring whole, as `snapshot` insists: a wrong size there stops the process.
        var samples = [Float](repeating: 0, count: AudioSampleBuffer.capacity)
        var magnitudes = [Float](repeating: 0, count: VisualizerFFT.size / 2)
        var smoothed = [Float](repeating: 0, count: bandCount)
        let state = Held()
        connection.onClose = { Task { @MainActor in state.open = false } }
        // Log-spaced edges over the 256 bins, about 40 Hz to 16 kHz at 48 kHz.
        // Each band at least one bin wider than the last, so the low ones are not repeats.
        var edges: [Int] = []
        for band in 0...bandCount {
            let low = 1.0, high = 200.0
            let edge = Int((low * pow(high / low, Double(band) / Double(bandCount))).rounded())
            edges.append(min(VisualizerFFT.size / 2 - 1, max(edge, (edges.last ?? 0) + 1)))
        }
        Task { @MainActor in
            while state.open {
                guard app.player.isPlaying else {
                    try? await Task.sleep(nanoseconds: 250_000_000)
                    continue
                }
                app.spectrumBuffer.snapshot(into: &samples)
                fft.magnitudes(of: samples, into: &magnitudes)
                var bands = [Double](repeating: 0, count: bandCount)
                for band in 0..<bandCount {
                    let from = edges[band], to = max(edges[band] + 1, edges[band + 1])
                    var peak: Float = 0
                    for bin in from..<min(to, magnitudes.count) { peak = max(peak, magnitudes[bin]) }
                    // Decibels over about 60 dB, falling back slowly as the window's bars do.
                    let level = max(0, min(1, (20 * log10(max(peak, 1e-6)) + 60) / 54))
                    smoothed[band] = max(level, smoothed[band] * 0.82)
                    bands[band] = (Double(smoothed[band]) * 1000).rounded() / 1000
                }
                let data = String(data: LocalAPI.encode(["bands": bands]), encoding: .utf8) ?? "{}"
                connection.send(EventStream.frame("levels", data))
                try? await Task.sleep(nanoseconds: 50_000_000)
            }
        }
    }
}

@MainActor
private final class Held {
    var open = true
}
