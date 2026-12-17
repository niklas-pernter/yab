#if PHANTOM_RUST
import Foundation
import PhantomTabs

extension Browser {
    /// A full save includes the rest of the parked spaces in the same plan.
    /// Writing them again from parked would drop every visiting page.
    func writeCheckpoint(now: Bool, full: Bool) {
        guard windowPurpose == .normal else { return }
        let current = spaceID, live = tabs
        let visits = live.indices.compactMap { i in
            live[i].homeSpace.map { PhantomCheckpointVisit(home: PhantomID(bytes: $0.uuid), slot: i) }
        }
        if visits.isEmpty && !full {
            writeRow(live, active: activeID, space: current, pairs: pairs, now: now)
            return
        }
        let aside = full ? parked.keys.map { PhantomID(bytes: $0.uuid) } : []
        // When no tabs are visiting, reuse the local array directly.
        let count = visits.isEmpty ? 0 : live.count
        var slots = [Int](repeating: 0, count: count)
        var rows = [PhantomCheckpointRow](repeating: .init(), count: 1 + visits.count + aside.count)
        let n = phantom_checkpoint_routes(PhantomID(bytes: current.uuid), PhantomID(bytes: Space.pinsID.uuid),
                                          count, visits, visits.count, aside, aside.count, &slots, &rows)
        for row in rows.prefix(n) {
            let space = UUID(uuid: row.space.bytes)
            let indices = slots[row.start..<(row.start + row.count)]
            if space == current {
                let local = visits.isEmpty ? live : indices.map { live[$0] }
                writeRow(local, active: activeID, space: current, pairs: pairs, now: now, includePins: !full)
            } else if let saved = parked[space] {
                var members = saved.tabs
                if !indices.isEmpty { members.append(contentsOf: indices.lazy.map { live[$0] }) }
                writeRow(members, active: saved.active, space: space, pairs: saved.pairs, now: now, includePins: !full)
            }
        }
        if full { writePins(now: now) }
    }

    /// The bridge never lends addresses, handles or titles to the planner.
    /// sessionEntry applies privacy, handoff and URL checks before either
    /// the local file or the other windows can see a page.
    func checkpointEntries(_ tabs: [Tab], space: UUID, shared: Bool, active: UUID?, pairs: [Pair])
        -> (entries: [Session.Entry], list: [Session.Entry], pins: Bool, pairs: [Session.Pair], front: Int?) {
        let mirrors = !shared && sharesKept
        var facts = tabs.map { tab in
            PhantomCheckpointTab(pinned: tab.pin != nil, kept: tab.kept, everywhere: tab.everywhere != nil,
                                 has_key: tab.keptKey != nil, listed: !shared && listed(tab),
                                 mail_agent: space == Space.mailID && MailChat.isAgents(tab),
                                 include: false, clear_key: false, new_key: false, mirror: false)
        }
        let pins = phantom_checkpoint_row(&facts, tabs.count, shared, mirrors)
        var entries: [Session.Entry] = [], list: [Session.Entry] = [], ids: [PhantomID] = []
        entries.reserveCapacity(tabs.count)
        ids.reserveCapacity(tabs.count)
        for (i, fact) in facts.enumerated() {
            let tab = tabs[i]
            if fact.clear_key { tab.keptKey = nil }
            guard fact.include else { continue }
            if fact.new_key { tab.keptKey = UUID() }
            let key = shared ? tab.everywhere ?? tab.id : fact.listed ? KeptEverywhere.key(tab) : tab.id
            let localTerminal = !shared && PhantomShellLaunch.eligible(tab)
                && TerminalPage.isTerminal(tab.pending ?? tab.address)
            guard var entry = sessionEntry(tab, id: localTerminal ? tab.id : key, localTerminal: localTerminal) else { continue }
            if fact.listed { list.append(entry) }
            if fact.mirror { entry.shared = true }
            entries.append(entry)
            ids.append(PhantomID(bytes: tab.id.uuid))
        }
        let result = PhantomWorkspace.save(pairs, active: active, written: ids)
        return (entries, list, pins, result.pairs, result.front)
    }
}
#endif
