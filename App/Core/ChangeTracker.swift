import Foundation
import Observation

/// Runs `body` now, and again each time anything it read changes: the server following
/// the player. Observation's own tracking, so it is the same on the phone and the
/// desktop, whose UI has an `Observer` of its own.
@MainActor
final class ChangeTracker {
    private var body: (@MainActor () -> Void)?

    init(_ body: @escaping @MainActor () -> Void) {
        self.body = body
        run()
    }

    func cancel() {
        body = nil
    }

    private func run() {
        guard let body else { return }
        withObservationTracking {
            body()
        } onChange: { [weak self] in
            Task { @MainActor in self?.run() }
        }
    }
}
