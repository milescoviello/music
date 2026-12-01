import Foundation
import Testing
@testable import MusicLogic

@Suite struct EqualizerProfilesTests {
    private let cans = OutputDevice(id: "bt-1", name: "Studio Cans")
    private let bassy = OutputDevice(id: "bt-2", name: "Bass Cans")
    private let punch = EqualizerCurve(isOn: true, bands: [3, 5, 4, 0, -1, -1, 0, 2, 3, 0], preamp: -2, presetName: "Punch")

    @Test func theFirstOutputKeepsWhatWasSetAndANewOneStartsOff() {
        var profiles = EqualizerProfiles()
        let first = profiles.switching(from: nil, current: punch, to: cans)
        #expect(first.curve == punch)
        #expect(first.isNew)

        let second = profiles.switching(from: cans, current: punch, to: bassy)
        #expect(second.curve == .off)
        #expect(second.isNew)

        let back = profiles.switching(from: bassy, current: .off, to: cans)
        #expect(back.curve == punch)
        #expect(!back.isNew)
    }

    @Test func whatIsSetWhileAnOutputPlaysIsItsOwn() {
        var profiles = EqualizerProfiles()
        _ = profiles.switching(from: nil, current: .off, to: cans)
        profiles.remember(punch, for: cans)
        _ = profiles.switching(from: cans, current: punch, to: bassy)
        #expect(profiles.switching(from: bassy, current: .off, to: cans).curve == punch)
        #expect(profiles.all.map(\.name) == ["Bass Cans", "Studio Cans"])
    }

    @Test func aTenBandFileIsTakenAsItIs() throws {
        let text = """
        Preamp: -4.2 dB
        Filter 1: ON PK Fc 31 Hz Gain -4.1 dB Q 1.41
        Filter 2: ON PK Fc 62 Hz Gain -0.9 dB Q 1.41
        Filter 3: ON PK Fc 125 Hz Gain -1.6 dB Q 1.41
        Filter 4: ON PK Fc 250 Hz Gain -2.1 dB Q 1.41
        Filter 5: ON PK Fc 500 Hz Gain -0.4 dB Q 1.41
        Filter 6: ON PK Fc 1000 Hz Gain -2.9 dB Q 1.41
        Filter 7: ON PK Fc 2000 Hz Gain 1.6 dB Q 1.41
        Filter 8: ON PK Fc 4000 Hz Gain 2.9 dB Q 1.41
        Filter 9: ON PK Fc 8000 Hz Gain 4.3 dB Q 1.41
        Filter 10: ON PK Fc 16000 Hz Gain -10.6 dB Q 1.41
        """
        let curve = try #require(EqualizerImport.parse(text))
        #expect(curve.bands == [-4.1, -0.9, -1.6, -2.1, -0.4, -2.9, 1.6, 2.9, 4.3, -10.6])
        #expect(curve.preamp == -4.2)
    }

    @Test func anExportReadsBackTheSame() throws {
        let bands: [Float] = [3, 5, 4, 0, -1, -1, 0, 2, 3, 0]
        let curve = try #require(EqualizerImport.parse(EqualizerImport.text(bands: bands, preamp: -2.5)))
        #expect(curve.bands == bands)
        #expect(curve.preamp == -2.5)
    }

    @Test func aParametricCurveIsMatchedAtEachBand() throws {
        let text = """
        Preamp: -6.0 dB
        Filter 1: ON LSC Fc 105 Hz Gain 6.0 dB Q 0.70
        Filter 2: ON PK Fc 3000 Hz Gain 3.0 dB Q 2.00
        Filter 3: OFF PK Fc 500 Hz Gain 9.0 dB Q 1.00
        """
        let curve = try #require(EqualizerImport.parse(text))
        #expect(curve.preamp == -6)
        #expect(curve.format.hasPrefix("parametric"))
        // The EQ's own response at each band comes out where the file's does.
        let rate = 48_000.0
        func eq(_ frequency: Double) -> Double {
            zip(Equalizer.frequencies, curve.bands).reduce(0) { sum, band in
                sum + Biquad.peaking(frequency: band.0, gain: Double(band.1), octaves: 1, sampleRate: rate)
                    .response(at: frequency, sampleRate: rate)
            }
        }
        func file(_ frequency: Double) -> Double {
            Biquad.lowShelf(frequency: 105, gain: 6, q: 0.7, sampleRate: rate).response(at: frequency, sampleRate: rate)
                + Biquad.peaking(frequency: 3_000, gain: 3, octaves: 2 / log(2) * asinh(1 / 4.0), sampleRate: rate)
                    .response(at: frequency, sampleRate: rate)
        }
        for frequency in Equalizer.frequencies {
            #expect(abs(eq(frequency) - file(frequency)) < 0.5, "at \(frequency) Hz")
        }
        // The filter switched off is left out: nothing near +9 at 500 Hz.
        #expect(abs(eq(500) - file(500)) < 0.5)
    }

    @Test func aGraphicEQIsMatchedAtEachBand() throws {
        let curve = try #require(EqualizerImport.parse("GraphicEQ: 20 -3; 1000 -3; 20000 -3"))
        let rate = 48_000.0
        for frequency in Equalizer.frequencies.dropLast() {
            let response = zip(Equalizer.frequencies, curve.bands).reduce(0.0) { sum, band in
                sum + Biquad.peaking(frequency: band.0, gain: Double(band.1), octaves: 1, sampleRate: rate)
                    .response(at: frequency, sampleRate: rate)
            }
            #expect(abs(response + 3) < 0.5, "at \(frequency) Hz")
        }
    }

    @Test func tenNumbersAreOnePerBand() throws {
        let curve = try #require(EqualizerImport.parse("5, 4, 2, 0, -1, -1, 0, 2, 3, 4"))
        #expect(curve.bands == [5, 4, 2, 0, -1, -1, 0, 2, 3, 4])
        #expect(curve.preamp == nil)
        let withPreamp = try #require(EqualizerImport.parse("Preamp: -3 dB\n5 4 2 0 -1 -1 0 2 3 20"))
        #expect(withPreamp.preamp == -3)
        // Past the EQ's reach, held at its end.
        #expect(withPreamp.bands.last == 12)
    }

    @Test func textWithNoCurveIsNothing() {
        #expect(EqualizerImport.parse("") == nil)
        #expect(EqualizerImport.parse("just some words, 3 of them") == nil)
    }

    @Test func aFileIsNamedForItsHeadphones() {
        #expect(EqualizerImport.name(fromFile: "Studio Cans FixedBandEQ.txt") == "Studio Cans")
        #expect(EqualizerImport.name(fromFile: "Studio Cans ParametricEQ.txt") == "Studio Cans")
        #expect(EqualizerImport.name(fromFile: "my curve.txt") == "my curve")
    }
}
