#if PHANTOM_RUST
import AppKit
import PhantomTabs

enum PhantomPageProcesses {
    static func limit(memory: UInt64) -> Int {
        phantom_process_limit(memory)
    }

    @MainActor static func budget(at pressure: Int?) -> (page: UInt64, worker: UInt64) {
        let limits = phantom_process_budget(ProcessInfo.processInfo.physicalMemory,
                                            Store.settings.double(forKey: "memory.heavy"),
                                            Store.settings.double(forKey: "memory.roomy"),
                                            Store.settings.double(forKey: "memory.agent"),
                                            pressure ?? 2)
        return (limits.page, limits.worker)
    }

    /// Lowest load first, in WebKit's order on ties. Check live eligibility
    /// on the main actor only until the first eligible process is found.
    @MainActor static func sibling<View>(_ processes: [[View]], limit: Int, site: (View) -> Bool,
                                         store: (View) -> Bool) -> View? {
        let loads = processes.map(\.count)
        var order = [Int](repeating: 0, count: loads.count)
        let used = phantom_process_order(loads, loads.count, max(0, limit), &order)
        for slot in order.prefix(used) {
            let views = processes[slot]
            guard views.allSatisfy(site), let view = views.first(where: store) else { continue }
            return view
        }
        return nil
    }

    /// Snapshot each native process ID once. Its slots are valid only for
    /// these pages, and a process is always considered with all its siblings.
    @MainActor static func groups<Page>(_ pages: [Page], workersOnly: Bool = false, pid: (Page) -> Int32?,
                                        worker: (Page) -> Bool = { _ in false }) -> [(pid: Int32, pages: [Page])] {
        var members: [PhantomProcessPage] = []
        for (slot, page) in pages.enumerated() {
            guard let id = pid(page) else { continue }
            members.append(PhantomProcessPage(slot: slot, pid: id, worker: workersOnly && worker(page)))
        }
        guard !members.isEmpty else { return [] }
        var groups = [PhantomProcessGroup](repeating: PhantomProcessGroup(), count: members.count)
        var slots = [Int](repeating: 0, count: members.count)
        let used = phantom_process_groups(members, members.count, workersOnly, &groups, &slots)
        return groups.prefix(used).map { group in
            let indices = slots[group.start..<(group.start + group.count)]
            return (group.pid, indices.map { pages[$0] })
        }
    }

    @MainActor static func memory(_ all: [PageProcesses.Process]) -> (totals: PhantomProcessTotals, rows: [PhantomProcessMemory]) {
        var samples = all.map { process in
            PhantomProcessMemory(bytes: process.footprint ?? 0, share: 0, views: process.views?.count ?? 0,
                                 measured: process.footprint != nil, known: process.views != nil)
        }
        let totals = phantom_process_memory(&samples, all.count)
        return (totals, samples)
    }

    @MainActor static func shares(_ all: [PageProcesses.Process]) -> [ObjectIdentifier: UInt64]? {
        let (totals, rows) = memory(all)
        guard totals.complete else { return nil }
        var out = [ObjectIdentifier: UInt64](minimumCapacity: totals.views)
        for i in rows.indices where rows[i].measured {
            guard let views = all[i].views else { return nil }
            for view in views { out[ObjectIdentifier(view)] = rows[i].share }
        }
        return out
    }
}
#endif
