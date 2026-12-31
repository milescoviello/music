import Testing
@testable import MusicLogic

struct PictureSyncTests {
    @Test func aPictureInTimeIsLeftAlone() {
        var sync = PictureSync()
        for behind in [0, 0.09, -0.09, 0.05] {
            #expect(sync.step(secondsBehind: behind) == .rate(1))
        }
    }

    @Test func aSmallErrorIsPlayedOutWithoutASeek() {
        for start in [0.3, -0.3, 1.2, -1.2] {
            var sync = PictureSync()
            var behind = start
            var ticks = 0
            var rates: Set<Double> = []
            while case let .rate(rate) = sync.step(secondsBehind: behind), rate != 1 {
                rates.insert(rate)
                behind -= (rate - 1) * 0.25
                ticks += 1
                #expect(ticks < 60)
                if ticks >= 60 { break }
            }
            #expect(rates.count == 1)
            #expect(abs(behind) < 0.04)
            #expect(sync.step(secondsBehind: behind) == .rate(1))
        }
    }

    @Test func aJumpIsFollowedWithASeek() {
        var sync = PictureSync()
        #expect(sync.step(secondsBehind: 0.3) == .rate(1.05))
        #expect(sync.step(secondsBehind: 40) == .seek)
        #expect(sync.step(secondsBehind: -40) == .seek)
        #expect(sync.step(secondsBehind: 0.05) == .rate(1))
    }
}
