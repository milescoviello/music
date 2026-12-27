import Foundation

final class Tally: @unchecked Sendable {
    private let lock = NSLock()
    private var raised = 0
    private var waiting: [UUID: CheckedContinuation<Void, Never>] = [:]

    var count: Int { lock.withLock { raised } }

    @discardableResult
    func raise() -> Int {
        let told = lock.withLock {
            raised += 1
            defer { waiting = [:] }
            return waiting
        }
        told.values.forEach { $0.resume() }
        return told.count
    }

    func past(_ seen: Int) async {
        let id = UUID()
        await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                let isOver = lock.withLock {
                    // The handler may have run already, with nothing to resume yet.
                    if raised > seen || Task.isCancelled { return true }
                    waiting[id] = continuation
                    return false
                }
                if isOver { continuation.resume() }
            }
        } onCancel: {
            lock.withLock { waiting.removeValue(forKey: id) }?.resume()
        }
    }
}
