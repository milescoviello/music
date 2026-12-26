import Foundation
import Testing
@testable import MusicLogic

struct DSPTests {
    private func sine(
        frequency: Double,
        amplitude: Float,
        seconds: Double,
        sampleRate: Double = 48_000
    ) -> [Float] {
        let count = Int(seconds * sampleRate)
        return (0..<count).map { index in
            amplitude * Float(sin(2 * Double.pi * frequency * Double(index) / sampleRate))
        }
    }

    @Test func aPeakingBandBoostsItsCentreByItsGainAndLeavesTheRestAlone() {
        let band = Biquad.peaking(frequency: 1_000, gain: 6, octaves: 1, sampleRate: 48_000)
        #expect(abs(band.response(at: 1_000, sampleRate: 48_000) - 6) < 0.05)
        #expect(abs(band.response(at: 50, sampleRate: 48_000)) < 0.3)
        #expect(abs(band.response(at: 15_000, sampleRate: 48_000)) < 0.3)
    }

    @Test func anOctaveBandIsAtHalfGainAnOctaveAway() {
        let band = Biquad.peaking(frequency: 1_000, gain: 12, octaves: 1, sampleRate: 48_000)
        let atHalfOctave = band.response(at: 1_000 * pow(2, 0.5), sampleRate: 48_000)
        #expect(abs(atHalfOctave - 6) < 0.6)
    }

    @Test func aBandPastNyquistIsDroppedNotBuilt() {
        let band = Biquad.peaking(frequency: 16_000, gain: 6, octaves: 1, sampleRate: 32_000)
        #expect(band.isIdentity)
        #expect(Biquad.peaking(frequency: 1_000, gain: 0, octaves: 1, sampleRate: 48_000).isIdentity)
    }

    @Test func aFullScaleSineMeasuresAboutMinusThreeLUFS() {
        // BS.1770's own calibration point: a 0 dBFS 997 Hz sine in one channel reads -3.01.
        let levels = LoudnessMeter.momentary(
            channels: [sine(frequency: 997, amplitude: 1, seconds: 2)],
            sampleRate: 48_000
        )
        let settled = levels.dropFirst(5).dropLast(5)
        #expect(settled.allSatisfy { abs($0 - -3.01) < 0.3 })
    }

    @Test func aTrackFedInBlocksMeasuresTheSameAsInOnePiece() throws {
        // Stereo, a length that is no multiple of the hop, and blocks that split windows
        // and hops anywhere: the readings must not depend on where the reads fell.
        let left = sine(frequency: 997, amplitude: 0.5, seconds: 3.37, sampleRate: 44_100)
            .enumerated().map { $0.element * Float($0.offset) / 150_000 }
        let right = sine(frequency: 220, amplitude: 0.2, seconds: 3.37, sampleRate: 44_100)
        let whole = LoudnessMeter.momentary(channels: [left, right], sampleRate: 44_100)

        var meter = try #require(MomentaryLoudness(sampleRate: 44_100, channels: 2))
        let sizes = [1, 4_409, 4_411, 17_640, 1_000, 30_000]
        var start = 0
        for block in 0... {
            guard start < left.count else { break }
            let end = min(left.count, start + sizes[block % sizes.count])
            meter.add([Array(left[start..<end]), Array(right[start..<end])])
            start = end
        }
        #expect(meter.finish() == whole)
        #expect(whole.count == Int((Double(left.count) / 4_410).rounded(.up)))
    }

    @Test func nothingToMeasureMeasuresNothing() {
        #expect(LoudnessMeter.momentary(channels: [], sampleRate: 48_000).isEmpty)
        #expect(LoudnessMeter.momentary(channels: [[]], sampleRate: 48_000).isEmpty)
        #expect(LoudnessMeter.momentary(channels: [[0.5]], sampleRate: 0).isEmpty)
    }

    @Test func integratedLoudnessIgnoresSilence() {
        var samples = sine(frequency: 997, amplitude: 0.1, seconds: 3)
        samples += [Float](repeating: 0, count: 48_000 * 3)
        let levels = LoudnessMeter.momentary(channels: [samples], sampleRate: 48_000)
        let integrated = LoudnessMeter.integrated(levels) ?? 0
        // -20 dBFS sine, -3 dB for being one channel's worth: about -23, silence or not.
        #expect(abs(integrated - -23) < 0.6)
    }

    @Test func aRampInterpolatesBetweenMeasurements() {
        let ramp = LoudnessRamp(levels: [-40, -30, -20, -10], hop: 0.1)
        #expect(abs(ramp.time(toReach: -25) - 0.15) < 0.0001)
        #expect(ramp.time(toReach: -50) == 0)
        // Never reached: no ramp, which means no overlap from this side.
        #expect(ramp.time(toReach: -5) == 0)
    }
}

struct EqualizerMigrationTests {
    @Test func aFiveBandCurveCarriesOverToTen() {
        let old: [Float] = [6, 3, 0, 0, 0]
        let new = Equalizer.resample(old, from: [60, 250, 1_000, 4_000, 12_000])
        #expect(new.count == Equalizer.bandCount)
        #expect(new[0] == 6)
        // 62.5 Hz is just past the old 60 Hz band, so just under its value.
        #expect(new[1] > 5.8 && new[1] < 6)
        #expect(new[5] == 0)
        #expect(new[2] < 6 && new[2] > 3)
    }

    @Test func aFlatCurveStaysFlatAndGarbageBecomesFlat() {
        #expect(Equalizer.resample([0, 0, 0, 0, 0], from: [60, 250, 1_000, 4_000, 12_000]).allSatisfy { $0 == 0 })
        #expect(Equalizer.resample([1, 2], from: [60]).allSatisfy { $0 == 0 })
    }
}
