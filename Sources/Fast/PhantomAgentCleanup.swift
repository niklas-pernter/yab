#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// One main-actor owner of the Rust deadline table. Neither the table nor
/// outstanding requests retain a page, a browser, or a private address.
@MainActor
final class PhantomAgentCleanup {
    private final class Storage {
        let pointer = phantom_agent_cleanup_new()!
        deinit { phantom_agent_cleanup_free(pointer) }
    }
    private let storage = Storage()

    struct Candidate {
        let browser: Browser
        let tab: Tab
        let owner: String
        let generation: UUID
        let immediate: Bool
        let looked: Bool
        let blocked: Bool
    }

    struct Request {
        let identity: PhantomPair
        let token: UInt64
        let interval: TimeInterval
    }

    enum Decision: UInt8 { case keep, close, immediate }

    private func identity(_ tab: UUID, generation: UUID) -> PhantomPair {
        PhantomPair(first: PhantomID(bytes: tab.uuid), second: PhantomID(bytes: generation.uuid))
    }

    func scan(_ candidates: [Candidate], now: TimeInterval, interval: TimeInterval?, sweep: Bool) -> [(Candidate, Request)] {
        var rows = candidates.map { candidate in
            PhantomAgentObservation(identity: identity(candidate.tab.id, generation: candidate.generation), request: 0,
                                    immediate: candidate.immediate, looked: candidate.looked,
                                    blocked: candidate.blocked, loading: candidate.tab.loading)
        }
        phantom_agent_cleanup_scan(storage.pointer, &rows, candidates.count, now, interval ?? 0, sweep)
        guard sweep, let interval else { return [] }
        var due: [(Candidate, Request)] = []
        for i in rows.indices where rows[i].request != 0 {
            due.append((candidates[i], Request(identity: rows[i].identity, token: rows[i].request, interval: interval)))
        }
        return due
    }

    func reset(now: TimeInterval) {
        phantom_agent_cleanup_reset(storage.pointer, now)
    }

    func acted(_ tab: UUID, generation: UUID, now: TimeInterval) -> Bool {
        phantom_agent_cleanup_acted(storage.pointer, identity(tab, generation: generation), now)
    }

    func answer(_ request: Request, now: TimeInterval, interval: TimeInterval?, valid: Bool,
                loading: Bool, busy: Bool?) -> Decision {
        let answer: UInt8 = busy.map { $0 ? 2 : 1 } ?? 0
        let action = phantom_agent_cleanup_reply(storage.pointer, request.identity, request.token,
                                                 now, interval ?? 0, valid, loading, answer)
        return Decision(rawValue: action) ?? .keep
    }

    static func oldest(_ tabs: [Tab], now: Date, limit: Int, busy: TimeInterval) -> [Tab] {
        guard tabs.count >= limit else { return [] }
        var rows = tabs.enumerated().map { i, tab in
            PhantomAgentPage(idle: now.timeIntervalSince(tab.touched), slot: i,
                             protected_page: tab.holdsTerminal || tab.handoff != nil || tab.permit != nil ||
                                 tab.answer != nil || tab.draft || tab.typing || tab.pin != nil || tab.kept)
        }
        let count = phantom_agent_awake(&rows, tabs.count, limit, busy)
        return rows.prefix(count).map { tabs[$0.slot] }
    }
}
#endif
