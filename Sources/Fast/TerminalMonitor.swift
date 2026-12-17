import Foundation

/// Tabs own their sessions. Polling must never keep a shell open.
@MainActor
final class TerminalMonitor<Session: AnyObject> {
    private let sessions = NSHashTable<Session>.weakObjects()
    private let update: (Session) -> Void
    private let delay: ((Session, TimeInterval) -> TimeInterval)?
    private(set) var timer: Timer?

    init(delay: ((Session, TimeInterval) -> TimeInterval)? = nil, update: @escaping (Session) -> Void) {
        self.delay = delay
        self.update = update
    }

    func wakeSoon() {
        guard let timer, timer.fireDate.timeIntervalSinceNow > 1 else { return }
        timer.fireDate = Date(timeIntervalSinceNow: 1)
    }

    func insert(_ session: Session) {
        sessions.add(session)
        guard timer == nil else { return wakeSoon() }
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
                if let delay = self.delay {
                    let now = ProcessInfo.processInfo.systemUptime
                    let wait = live.reduce(TimeInterval.infinity) { min($0, delay($1, now)) }
                    if wait > 1 { clock.fireDate = Date(timeIntervalSinceNow: wait) }
                }
            }
        }
        clock.tolerance = 0.1
        timer = clock
    }
}

#if PHANTOM_RUST
/// A process group leader can exit between PTY samples. The notification
/// only requests a fresh foreground query. It never closes a session.
final class TerminalJobExit {
    private let source: DispatchSourceProcess

    init(group: pid_t, changed: @escaping @MainActor () -> Void) {
        source = DispatchSource.makeProcessSource(identifier: group, eventMask: .exit, queue: .main)
        source.setEventHandler { MainActor.assumeIsolated { changed() } }
        source.resume()
    }

    deinit { source.cancel() }
}
#endif
