import Foundation

/// Tabs own their sessions. Polling must never keep a shell open.
@MainActor
final class TerminalMonitor<Session: AnyObject> {
    private let sessions = NSHashTable<Session>.weakObjects()
    private let update: (Session) -> Void
    private(set) var timer: Timer?

    init(update: @escaping (Session) -> Void) {
        self.update = update
    }

    func insert(_ session: Session) {
        sessions.add(session)
        guard timer == nil else { return }
        let clock = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] clock in
            MainActor.assumeIsolated {
                guard let self else { clock.invalidate(); return }
                let live = self.sessions.allObjects
                if live.isEmpty {
                    clock.invalidate()
                    self.timer = nil
                    return
                }
                for session in live { self.update(session) }
            }
        }
        clock.tolerance = 0.1
        timer = clock
    }
}
