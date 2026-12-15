#if PHANTOM_RUST
import Foundation
import PhantomTabs

enum PhantomRuntime {
    static func residency(_ entries: [(used: Double, bytes: Int, busy: Bool)], minimum: Int, budget: Int) -> [PhantomSurface] {
        var rows = entries.enumerated().map { i, e in
            PhantomSurface(used: e.used, bytes: e.bytes, slot: i, busy: e.busy, hold: false)
        }
        phantom_residency(&rows, entries.count, max(0, minimum), max(0, budget))
        return rows
    }

    static func pressure(level: Int, elapsed: Double?, expiry: Double) -> PhantomPressurePlan {
        phantom_pressure(Int32(clamping: level), elapsed ?? -1, expiry)
    }

    @MainActor static func schedule(_ tabs: [Tab], running: Dictionary<UUID, Tab>.Keys) -> [Tab] {
        var jobs = tabs.indices.map { PhantomJob(id: PhantomID(bytes: tabs[$0].id.uuid), slot: $0) }
        let active = running.map { PhantomID(bytes: $0.uuid) }
        let count = phantom_schedule(&jobs, tabs.count, active, active.count)
        return jobs.prefix(count).map { tabs[$0.slot] }
    }

    static func moves(before: [UUID], now: [UUID]) -> [(Int, UUID)] {
        let old = before.map { PhantomID(bytes: $0.uuid) }
        let current = now.map { PhantomID(bytes: $0.uuid) }
        var changes = [PhantomJob](repeating: PhantomJob(), count: old.count)
        let count = phantom_moves(old, old.count, current, current.count, &changes)
        return changes.prefix(count).map { ($0.slot, UUID(uuid: $0.id.bytes)) }
    }

    static func gauge(_ steps: [Hoard.Step]) -> Double? {
        let input = steps.map { PhantomTransferStep(fraction: $0.fraction ?? 0, known: $0.fraction != nil, started: $0.got > 0) }
        let progress = phantom_gauge(input, input.count)
        return progress.isNaN ? nil : progress
    }

    /// Intern equal WebKit actions using the same canonical keys as the
    /// reference compiler. An exception resets combining within its part.
    static func partition(_ body: ArraySlice<Filters.Rule>, room: Int, tail: Int, cap: Int) -> [Int]? {
        guard room > 0, tail <= cap else { return nil }
        if body.isEmpty { return tail == 0 ? [] : [body.endIndex] }
        var keys: [Filters.Rule: Int] = [:]
        let labels = Filters.UniversalActions()
        let actions = body.map { rule -> PhantomAction in
            if rule.action == .allow { return PhantomAction(key: 0, kind: 2) }
            if !rule.ifDomain.isEmpty || !rule.unlessDomain.isEmpty { return PhantomAction(key: 0, kind: 1) }
            if case .hide = rule.action, rule.filter.hasPrefix("^[a-z-]+://") { return PhantomAction(key: 0, kind: 0) }
            let key = labels.key(rule)
            if let n = keys[key] { return PhantomAction(key: n, kind: 3) }
            let n = keys.count
            keys[key] = n
            return PhantomAction(key: n, kind: 3)
        }
        var ends = [Int](repeating: 0, count: actions.count)
        let count = phantom_partition(actions, actions.count, room, tail, cap, &ends)
        guard count <= ends.count else { return nil }
        return ends.prefix(count).map { body.startIndex + $0 }
    }
}
#endif
