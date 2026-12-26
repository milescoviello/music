import Foundation
import Testing
@testable import MusicLogic

struct SoundEnhancementTests {
    @Test func levelsStartGentleAndStayInRange() {
        var enhancement = SoundEnhancement()
        #expect(!enhancement.isOn && enhancement.summary == "off")
        #expect(enhancement[.room] == 0.25 && enhancement[.shimmer] == 0.4)
        enhancement[.depth] = 1.4
        enhancement[.energy] = -1
        #expect(enhancement[.depth] == 1 && enhancement[.energy] == 0)
        enhancement.isOn = true
        #expect(enhancement.summary == "on, shimmer 40%, room 25%, stage 40%, depth 100%, energy 0%")
    }
}
