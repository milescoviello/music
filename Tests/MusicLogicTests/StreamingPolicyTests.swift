import Foundation
import Testing
@testable import MusicLogic

struct StreamingPolicyTests {
    private func song(suffix: String = "flac", bitRate: Int? = 900) -> Song {
        var song = Song(id: "s", title: "S")
        song.suffix = suffix
        song.bitRate = bitRate
        return song
    }

    @Test func maximumAsksForTheStoredFile() {
        let policy = StreamingPolicy()
        #expect(policy.variant(for: song(), on: .wifi) == .original)
        #expect(policy.variant(for: song(), on: .cellular) == .original)
    }

    @Test func aCeilingConvertsOnlyWhatIsAboveIt() {
        var policy = StreamingPolicy()
        policy.cellularQuality = .kbps128
        #expect(policy.variant(for: song(), on: .cellular) == .mp3(kbps: 128))
        // Converting a 128 kbps MP3 to 128 kbps would only add a generation of loss.
        #expect(policy.variant(for: song(suffix: "mp3", bitRate: 128), on: .cellular) == .original)
        #expect(policy.variant(for: song(suffix: "mp3", bitRate: 320), on: .cellular) == .mp3(kbps: 128))
        #expect(policy.variant(for: song(), on: .wifi) == .original)
    }

    @Test func undecodableContainersAreAlwaysConverted() {
        var policy = StreamingPolicy()
        #if os(Linux)
        // FFmpeg decodes them all, so they are only converted when the quality asks.
        #expect(policy.variant(for: song(suffix: "opus", bitRate: 160), on: .wifi) == .original)
        policy.wifiQuality = .kbps192
        #expect(policy.variant(for: song(suffix: "opus", bitRate: 160), on: .wifi) == .original)
        #else
        #expect(policy.variant(for: song(suffix: "opus", bitRate: 160), on: .wifi) == .mp3(kbps: 320))
        policy.wifiQuality = .kbps192
        #expect(policy.variant(for: song(suffix: "ogg"), on: .wifi) == .mp3(kbps: 192))
        #endif
    }

    @Test func downloadsWinAccordingToTheSettingButAlwaysOffline() {
        var policy = StreamingPolicy()
        #expect(policy.usesDownload(on: .wifi))

        policy.preferDownloads = .onCellular
        #expect(!policy.usesDownload(on: .wifi))
        #expect(policy.usesDownload(on: .cellular))

        policy.preferDownloads = .never
        #expect(!policy.usesDownload(on: .cellular))
        #expect(policy.usesDownload(on: .offline))
    }

    @Test func onlyNextTrackStillCachesTheNextTrack() {
        var policy = StreamingPolicy()
        policy.wifiCacheAhead = 0
        #expect(policy.tracksAhead(on: .wifi) == 1)
        #expect(policy.tracksAhead(on: .cellular) == 25)
        #expect(policy.tracksAhead(on: .offline) == 0)
    }

    @Test func cellularNeverCachesLessFarAheadThanWiFi() {
        var policy = StreamingPolicy()
        policy.wifiCacheAhead = 40
        policy.cellularCacheAhead = 5
        #expect(policy.tracksAhead(on: .cellular) == 40)
        policy.cellularCacheAhead = 25
        policy.wifiCacheAhead = 15
        #expect(policy.tracksAhead(on: .cellular) == 25)
    }

    @Test func theOriginalIsFetchedRawSoItCanBeSeeked() {
        let query = StreamingPolicy.streamQuery(for: song(), variant: .original)
        #expect(query["format"] == "raw")
        let converted = StreamingPolicy.streamQuery(for: song(), variant: .mp3(kbps: 96))
        #expect(converted["format"] == "mp3")
        #expect(converted["maxBitRate"] == "96")
    }

    @Test func aPolicyFromAnOlderBuildStillDecodes() throws {
        let stored = try JSONEncoder().encode(StreamingPolicy())
        let decoded = try JSONDecoder().decode(StreamingPolicy.self, from: stored)
        #expect(decoded == StreamingPolicy())

        // Only some of the fields, as a build with fewer settings would have written.
        let partial = try JSONDecoder().decode(StreamingPolicy.self, from: Data(#"{"cellularQuality":128}"#.utf8))
        #expect(partial.cellularQuality == .kbps128)
        #expect(partial.wifiCacheAhead == 15)
    }
}

struct TrackShapeTests {
    private let sampleRate = 48_000.0

    private func tone(seconds: Double, amplitude: Float = 0.5, envelope: (Double) -> Double = { _ in 1 }) -> [Float] {
        let count = Int(seconds * sampleRate)
        return (0..<count).map { index in
            let t = Double(index) / sampleRate
            let fraction = t / seconds
            return amplitude * Float(envelope(fraction)) * Float(sin(2 * .pi * 1_000 * t))
        }
    }

    /// The tones below measure about −9 LUFS momentary. A steady tone never rises
    /// above its own integrated loudness, so a threshold of "loudness + 2 dB" would
    /// never be crossed; music does. A track gain of −6 dB (loudness −12, threshold
    /// −10) stands in for that, the way a real track's ReplayGain does.
    @Test func aLongFadeOutMeasuresAsALongOutro() throws {
        let steady = tone(seconds: 15)
        let fading = tone(seconds: 15) { 1 - $0 }
        let shape = try #require(TrackShape.measure(channels: [steady + fading], sampleRate: sampleRate))
        let threshold = SweetFades.threshold(loudness: -12)

        let outro = shape.outro.time(toReach: threshold)
        let intro = shape.intro.time(toReach: threshold)
        #expect(outro > 2)
        #expect(intro < 0.5)
    }

    @Test func aStoredShapeRoundTrips() throws {
        let shape = try #require(TrackShape.measure(channels: [tone(seconds: 4)], sampleRate: sampleRate))
        let decoded = try JSONDecoder().decode(TrackShape.self, from: JSONEncoder().encode(shape))
        #expect(decoded == shape)
    }

    @Test func theRampsAreTheFirstAndLastFifteenSeconds() throws {
        // A minute: quiet, loud through the middle, quiet again. Each ramp sees only its
        // own end, and the loudness is the whole track's, so it is the loud middle's.
        let track = tone(seconds: 15, amplitude: 0.05) + tone(seconds: 30) + tone(seconds: 15, amplitude: 0.05)
        let shape = try #require(TrackShape.measure(channels: [track], sampleRate: sampleRate))
        #expect(shape.intro.levels.count == 150)
        #expect(shape.outro.levels.count == 150)
        // The intro's last few windows reach into the loud part; the outro's all start
        // inside the quiet end.
        #expect(shape.intro.levels.prefix(140).allSatisfy { $0 < -25 })
        #expect(shape.outro.levels.allSatisfy { $0 < -25 })
        #expect(abs((shape.measuredLoudness ?? 0) - -9) < 1)
        #expect(TrackShape.measure(momentary: []) == nil)
    }

    @Test func theSeekbarLevelsAreFlooredThenAveragedInDecibels() throws {
        // 256 readings into 128: each level is the mean of a pair, after the floor, so a
        // −80 beside a −20 averages to −30 rather than to −50 or to the louder one.
        let readings = (0..<256).map { Float($0.isMultiple(of: 2) ? -80 : -20) }
        let levels = TrackShape.levels(fromMomentary: readings)
        #expect(levels.count == TrackShape.levelPoints)
        #expect(levels.allSatisfy { $0 == -30 })

        // Unequal spans split at i * n / points, as the service does: 5 into 2 is 2 and 3.
        #expect(TrackShape.levels(fromMomentary: [-10, -20, -30, -40, -50], points: 2) == [-15, -36.7])
        #expect(TrackShape.levels(fromMomentary: [-12.34, -99]) == [-12.3, -40])
        #expect(TrackShape.levels(fromMomentary: []).isEmpty)
    }

    @Test func aWholeTrackMeasuresToTheSeekbarsLevels() throws {
        let track = tone(seconds: 10, amplitude: 0.05) + tone(seconds: 10)
        let shape = try #require(TrackShape.measure(channels: [track], sampleRate: sampleRate))
        let levels = try #require(shape.levels)
        #expect(levels.count == 128)
        #expect(levels.first! < levels.last! - 15)
        #expect(levels.allSatisfy { $0 >= TrackShape.levelFloor })
    }

    @Test func olderStoredShapesStillDecode() throws {
        // Before the seekbar: ramps only. Then a 0…1 power envelope, now ignored.
        for old in [
            #"{"intro":{"levels":[-20],"hop":0.1},"outro":{"levels":[-20],"hop":0.1}}"#,
            #"{"intro":{"levels":[-20],"hop":0.1},"outro":{"levels":[-20],"hop":0.1},"measuredLoudness":-14,"envelope":[0.5,1]}"#,
        ] {
            let shape = try JSONDecoder().decode(TrackShape.self, from: Data(old.utf8))
            #expect(shape.levels == nil)
            #expect(shape.intro.levels == [-20])
        }
    }
}
