import Foundation
import Testing
@testable import MusicLogic

/// The analysis document as the server serves it, invented: what the player reads of it.
struct TrackAnalysisTests {
    private let document = """
    {"version":3,"duration":12.5,"loudness":{"integrated":-9.5,"range":4.0,"truePeak":-0.3,"samplePeak":-0.5,"rms":-12.0},\
    "levels":[-40.0,-12.0],"tempo":{"bpm":120.0,"confidence":3.9,"beats":[0.5,1.0],"downbeats":[0.5],"meter":4},\
    "key":{"tonic":"A","scale":"minor","strength":0.8},"chords":[{"start":0.0,"end":2.0,"label":"Am"}],\
    "sections":[{"start":0.0,"end":6.0,"group":"A","name":"verse"},{"start":6.0,"end":12.5,"group":"B","name":"chorus"}],\
    "novelty":{"rate":2.0,"values":[0.0]},"energy":{"rate":2.0,"values":[-20.0]},\
    "spectrogram":{"bands":2,"rate":4.0,"lowHz":40.0,"highHz":11000.0,"floorDb":-80.0,"ceilingDb":0.0,"data":"AP8="},\
    "vocals":{"share":0.5,"spans":[{"start":3.0,"end":6.0}],"instrumental":false},"tags":[{"name":"rock","score":0.4}],\
    "fingerprint":{"rate":43.07,"data":"AQAAAA=="},"summary":{"brightness":2000.0,"stereoWidth":0.2,"tuning":-3.0,\
    "silenceAtStart":0.1,"silenceAtEnd":0.2,"intro":null,"outro":null,"peakToLoudness":9.2,"crest":11.5,"energy":0.5,\
    "pitchClasses":[1.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.5,0.0,0.0]}}
    """

    private func decoded() throws -> TrackAnalysis {
        try JSONDecoder().decode(TrackAnalysis.self, from: Data(document.utf8))
    }

    @Test func theDocumentReads() throws {
        let analysis = try decoded()
        #expect(analysis.duration == 12.5)
        #expect(analysis.tempo?.downbeats == [0.5])
        #expect(analysis.spectrogram.cells() == [0, 255])
        #expect(analysis.summary.pitchClasses.count == 12)
        #expect(analysis.vocals?.instrumental == false)
    }

    @Test func theSectionPlayingIsFound() throws {
        let analysis = try decoded()
        #expect(analysis.section(at: 2)?.name == "verse")
        #expect(analysis.section(at: 6)?.name == "chorus")
        #expect(analysis.section(at: 13) == nil)
    }

    @Test func aSpectrogramThatDoesNotFillItsColumnsHasNoCells() {
        let odd = TrackAnalysis.Spectrogram(bands: 2, rate: 4, lowHz: 40, highHz: 11_000, data: "AAEC")
        #expect(odd.cells() == nil)
    }

    @Test func theHeatRunsFromNearBlackToPaleYellow() {
        #expect(AnalysisPalette.heat.count == 256 * 3)
        #expect(Array(AnalysisPalette.heat[0..<3]) == [8, 6, 20])
        #expect(Array(AnalysisPalette.heat[765..<768]) == [252, 245, 180])
    }

    @Test func sectionGroupsHaveTheirColours() {
        let first = AnalysisPalette.group("A")
        #expect([first.red, first.green, first.blue] == [0.36, 0.62, 0.98])
        let ninth = AnalysisPalette.group("I")
        #expect([ninth.red, ninth.green, ninth.blue] == [first.red, first.green, first.blue])
    }

    @Test func frequenciesFallWhereTheLogBandsPutThem() throws {
        let spectrogram = try decoded().spectrogram
        #expect(spectrogram.heightFraction(ofHertz: 40) == 0)
        #expect(abs((spectrogram.heightFraction(ofHertz: 11_000) ?? 0) - 1) < 1e-9)
        let middle = (40 * 11_000.0).squareRoot()
        #expect(abs((spectrogram.heightFraction(ofHertz: middle) ?? 0) - 0.5) < 1e-9)
        #expect(spectrogram.heightFraction(ofHertz: 20) == nil)
    }

    @Test func timeLabelsStayApartAtAnyZoom() {
        #expect(TimelineScale.labelStep(duration: 240, width: 360) == 60)
        #expect(TimelineScale.labelStep(duration: 240, width: 360 * 8) == 5)
        #expect(TimelineScale.labelStep(duration: 3_600, width: 100) == 600)
    }
}
