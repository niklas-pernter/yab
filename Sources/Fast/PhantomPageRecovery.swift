#if PHANTOM_RUST
import Foundation
import PhantomTabs

enum PhantomPageRecovery {
    enum End: UInt8 { case gather, reload, native, memoryStop, halt, loop, stale }
    enum Revival: UInt8 { case leave, recover, reopen, probe, webKit, remote }

    final class History {
        private let pointer = phantom_page_ends_new()!
        deinit { phantom_page_ends_free(pointer) }

        @MainActor func settle(_ batch: [PageEnds.Ended], now: TimeInterval) -> [(end: PageEnds.Ended, again: Bool)] {
            var events = batch.map {
                PhantomEndedPage(id: PhantomID(bytes: $0.id.uuid), requested: $0.reason == .requested, again: false)
            }
            phantom_page_ends_settle(pointer, &events, batch.count, now, PageEnds.window, PageEnds.limit)
            return batch.indices.map { (batch[$0], events[$0].again) }
        }
    }

    /// A scheduled check has no authority over a different view or a
    /// navigation that began while its answer was in flight.
    @MainActor final class Request {
        private weak var page: (any PageHandle)?
        private let generation: Int
        private let revision: Int
        private let started: TimeInterval?
        private let address: URL?
        private let issued = ProcessInfo.processInfo.systemUptime

        init(_ tab: Tab) {
            page = tab.builtPage
            generation = tab.recoveryGeneration
            revision = tab.engineNavigationRevision
            started = tab.askedAt
            address = tab.address
        }

        func current(_ tab: Tab) -> Bool {
            guard let page else { return false }
            return !tab.gone && !tab.asleep && tab.builtPage === page && tab.recoveryGeneration == generation
                && tab.engineNavigationRevision == revision && tab.askedAt == started && tab.address == address
        }

        func awaiting(_ tab: Tab) -> Bool {
            current(tab) && ProcessInfo.processInfo.systemUptime - issued < 1.5
        }
    }

    static func termination(chromium: Bool = false, requested: Bool = false, ending: Bool = false,
                            outgrown: Bool = false, halting: Bool = false, repeated: Bool? = nil,
                            active: Bool = false, blank: Bool = false) -> End {
        let event = PhantomTermination(chromium: chromium, requested: requested, ending: ending,
                                       outgrown: outgrown, halting: halting, settled: repeated != nil,
                                       repeated: repeated == true, active: active, blank: blank)
        return End(rawValue: phantom_page_termination(event)) ?? .native
    }

    @MainActor static func revival(_ tab: Tab, reported: Bool = false) -> Revival {
        var facts = PhantomRevival(gone: tab.gone, webkit: tab.engineKind == .webKit, stale: tab.stale,
                                   blank: tab.isBlank, pending: tab.pending != nil, loading: tab.loading,
                                   failed: tab.failure != nil, hollow: false, address: tab.address != nil,
                                   reported: reported)
        let action = Revival(rawValue: phantom_page_revival(facts)) ?? .leave
        // Query the live URL only for a WebKit view eligible for a probe.
        guard action == .probe, tab.hollow else { return action }
        facts.hollow = true
        return Revival(rawValue: phantom_page_revival(facts)) ?? .leave
    }

    static func load(tries: Int, attached: Bool, waitForWindow: Bool, history: Bool, behind: Bool) -> PhantomPageLoad {
        phantom_page_load(tries, attached, waitForWindow, history, behind)
    }
}
#endif
