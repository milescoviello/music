import Foundation
import MetricKit

/// Why the app stopped, in the log: "music randomly stopped for no reason" (11-29) was the
/// app relaunched a minute after it last played, and nothing said whether iOS had ended it
/// for memory or it had crashed.
///
/// Two sources. At launch, whether the run before ended while music was playing (the app
/// keeps a note of playing, cleared when it pauses). And iOS's own reports through MetricKit:
/// crash, hang and CPU reports the launch after, and a day's count of the ways the app was
/// ended in the background.
final class ExitReports: NSObject, MXMetricManagerSubscriber, @unchecked Sendable {
    static let shared = ExitReports()

    private static let playingKey = "lastRun.playingSince"

    func start() {
        let defaults = UserDefaults.standard
        let since = defaults.double(forKey: Self.playingKey)
        if since > 0 {
            let at = Date(timeIntervalSince1970: since).formatted(date: .abbreviated, time: .standard)
            record("the last run ended while music was playing (since \(at)): iOS ended the app, it crashed, or it was swiped away")
            defaults.removeObject(forKey: Self.playingKey)
        }
        MXMetricManager.shared.add(self)
    }

    /// Kept current by the player: the note that a run ending now ended mid-music.
    static func notePlaying(_ isPlaying: Bool) {
        let defaults = UserDefaults.standard
        if isPlaying {
            if defaults.double(forKey: playingKey) == 0 { defaults.set(Date.now.timeIntervalSince1970, forKey: playingKey) }
        } else {
            defaults.removeObject(forKey: playingKey)
        }
    }

    func didReceive(_ payloads: [MXDiagnosticPayload]) {
        for payload in payloads {
            for crash in payload.crashDiagnostics ?? [] {
                let meta = crash.metaData
                var parts = ["crash in \(meta.applicationBuildVersion)"]
                if let type = crash.exceptionType { parts.append("exception \(type)") }
                if let code = crash.exceptionCode { parts.append("code \(code)") }
                if let signal = crash.signal { parts.append("signal \(signal)") }
                if let reason = crash.terminationReason { parts.append(reason) }
                if let objc = crash.exceptionReason { parts.append("\(objc.exceptionName): \(objc.composedMessage)") }
                parts.append("frames: \(Self.topFrames(crash.callStackTree))")
                record(parts.joined(separator: ", "))
            }
            for hang in payload.hangDiagnostics ?? [] {
                record("hang of \(hang.hangDuration.formatted()) in \(hang.metaData.applicationBuildVersion), frames: \(Self.topFrames(hang.callStackTree))")
            }
            for cpu in payload.cpuExceptionDiagnostics ?? [] {
                record("too much CPU: \(cpu.totalCPUTime.formatted()) over \(cpu.totalSampledTime.formatted()), frames: \(Self.topFrames(cpu.callStackTree))")
            }
        }
    }

    func didReceive(_ payloads: [MXMetricPayload]) {
        for payload in payloads {
            guard let exits = payload.applicationExitMetrics else { continue }
            let background = exits.backgroundExitData
            let counts: [(String, Int)] = [
                ("normal", background.cumulativeNormalAppExitCount),
                ("memory limit", background.cumulativeMemoryResourceLimitExitCount),
                ("memory pressure", background.cumulativeMemoryPressureExitCount),
                ("CPU limit", background.cumulativeCPUResourceLimitExitCount),
                ("watchdog", background.cumulativeAppWatchdogExitCount),
                ("suspended holding a file lock", background.cumulativeSuspendedWithLockedFileExitCount),
                ("background task overran", background.cumulativeBackgroundTaskAssertionTimeoutExitCount),
                ("crash", background.cumulativeAbnormalExitCount),
                ("bad access", background.cumulativeBadAccessExitCount),
                ("illegal instruction", background.cumulativeIllegalInstructionExitCount),
            ].filter { $0.1 > 0 }
            guard !counts.isEmpty else { continue }
            let range = "\(payload.timeStampBegin.formatted(date: .abbreviated, time: .shortened)) to \(payload.timeStampEnd.formatted(date: .omitted, time: .shortened))"
            record("ended in the background, \(range): " + counts.map { "\($0.1) \($0.0)" }.joined(separator: ", "))
        }
    }

    /// The first few frames of the crashed thread, as binary and offset: enough to tell this
    /// app's code from the system's, unsymbolicated as they are.
    private static func topFrames(_ tree: MXCallStackTree) -> String {
        guard let json = try? JSONSerialization.jsonObject(with: tree.jsonRepresentation()) as? [String: Any],
              let stacks = json["callStacks"] as? [[String: Any]]
        else { return "none" }
        let thread = stacks.first { ($0["threadAttributed"] as? Bool) == true } ?? stacks.first
        var frames: [String] = []
        var level = (thread?["callStackRootFrames"] as? [[String: Any]])?.first
        while let frame = level, frames.count < 8 {
            let binary = frame["binaryName"] as? String ?? "?"
            let offset = frame["offsetIntoBinaryTextSegment"] as? Int ?? 0
            frames.append("\(binary)+\(offset)")
            level = (frame["subFrames"] as? [[String: Any]])?.first
        }
        return frames.isEmpty ? "none" : frames.joined(separator: " < ")
    }

    private func record(_ line: String) {
        Task { await Diagnostics.shared.record("exit", line) }
    }
}
