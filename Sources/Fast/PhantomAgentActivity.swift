#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A single main-actor snapshot. Sessions, tabs, text and localized search
/// stay here. Rust sees only identities, timing and state for this pass.
@MainActor
struct PhantomAgentActivity {
    enum Scope { case summary, workers, lines }

    private let scope: Scope
    private let query: String
    private let now: Date
    private var items: [PhantomActivityItem] = []
    private var sources: [(session: Agents.Session?, tab: Tab?, message: String?)] = []
    private var sites: [String: Int] = [:]

    init(for scope: Scope, query: String = "", now: Date = Date()) {
        self.scope = scope
        self.query = query
        self.now = now
    }

    init(_ browser: Browser, for scope: Scope, query: String = "") {
        self.init(for: scope, query: query)
        // Summary and workers already check the setting at entry.
        if scope != .lines || AgentRow.on {
            for tab in browser.browserCore.activityTabs(in: browser, shells: false) ?? browser.tabs {
                if let owner = AgentRow.owner(of: tab) { append(owner, tab: tab) }
            }
            for session in Agents.shared.sessions where session.routine != nil && session.state.live && AgentRow.rowed(session) {
                append(session, tab: nil)
            }
        }
        if scope != .workers {
            // Same order as TerminalSession.tabs, without flattening every
            // window and all parked workspaces on each status refresh.
            let windows = BrowserWindows.shared.browsers
            for window in (windows.isEmpty ? [browser] : windows) {
                if let owners = window.browserCore.activityTabs(in: window, shells: true) {
                    appendTerminals(in: owners)
                } else {
                    appendTerminals(in: window.tabs)
                    for row in window.parked.values { appendTerminals(in: row.tabs) }
                }
            }
        }
    }

    private mutating func appendTerminals(in tabs: [Tab]) {
        for tab in tabs {
            guard let terminal = tab.terminal, matches(tab), let pose = terminal.pose else { continue }
            append(terminal: tab, state: .init(pose: pose), message: scope == .lines ? terminal.statusMessage : nil)
        }
    }

    private func matches(_ tab: Tab) -> Bool {
        query.isEmpty || tab.label.lowercased().contains(query) ||
            (tab.address?.host()?.lowercased().contains(query) ?? false)
    }

    mutating func append(_ session: Agents.Session, tab: Tab?) {
        var item = PhantomActivityItem()
        item.owner = UInt64(UInt(bitPattern: ObjectIdentifier(session)))
        item.live = session.state.live
        item.attached = session.state == .attached
        item.idle = now.timeIntervalSince(session.touched)
        item.tab = tab != nil
        let handoff = scope == .workers ? nil : tab?.handoff
        item.handoff = handoff != nil
        if scope == .lines {
            if let tab {
                item.matched = matches(tab)
                item.shell = tab.holdsTerminal
                item.touched = tab.touched.timeIntervalSinceReferenceDate
                if item.matched && !item.handoff && !item.shell && (!item.live || item.attached) {
                    let site = tab.address?.host() ?? tab.id.uuidString
                    if let slot = sites[site] {
                        item.site = slot
                    } else {
                        item.site = sites.count + 1
                        sites[site] = item.site
                    }
                }
            } else {
                item.matched = query.isEmpty || (session.title ?? session.name).lowercased().contains(query)
            }
        }
        items.append(item)
        sources.append((session, tab, handoff))
    }

    mutating func append(terminal tab: Tab, state: PhantomTerminals.State, message: String?) {
        var item = PhantomActivityItem()
        item.tab = true
        item.shell = true
        item.terminal = state.rawValue
        item.matched = true
        if scope == .lines { item.touched = tab.touched.timeIntervalSinceReferenceDate }
        items.append(item)
        sources.append((nil, tab, message))
    }

    func shown() -> AgentRow.Shown? {
        guard !items.isEmpty else { return nil }
        let result = phantom_activity_summary(items, items.count, AgentFeed.rests)
        guard result.total > 0, sources.indices.contains(result.first) else { return nil }
        let source = sources[result.first]
        if result.asking {
            guard let tab = source.tab else { return nil }
            return result.total == 1 ? .asks(tab) : .many(result.total, tab)
        }
        if result.total > 1 { return .working("\(result.total) agents") }
        if let session = source.session { return .working(session.title ?? session.name) }
        guard let tab = source.tab else { return nil }
        return .working(tab.label)
    }

    private func grouped<T>(panel: Bool, _ make: (PhantomActivityGroup, [Tab]) -> T?) -> [T] {
        guard !items.isEmpty else { return [] }
        var groups = [PhantomActivityGroup](repeating: PhantomActivityGroup(), count: items.count)
        var members = [Int](repeating: 0, count: items.count)
        let count = panel
            ? phantom_activity_lines(items, items.count, AgentFeed.rests, &groups, &members)
            : phantom_activity_workers(items, items.count, AgentFeed.rests, &groups, &members)
        return groups.prefix(count).compactMap { group in
            let tabs = members[group.start..<(group.start + group.count)].compactMap { sources[$0].tab }
            return make(group, tabs)
        }
    }

    func workers() -> [AgentRow.Worker] {
        grouped(panel: false) { group, tabs in
            guard let session = sources[group.lead].session else { return nil }
            return AgentRow.Worker(session: session, tabs: tabs)
        }
    }

    func lines() -> [AgentRow.Line] {
        grouped(panel: true) { group, tabs in
            let source = sources[group.lead]
            guard let part = AgentRow.Line.Part(rawValue: Int(group.part)) else { return nil }
            let words: String
            if let session = source.session {
                switch part {
                case .asks: words = source.message ?? "Needs you"
                case .working:
                    let text = AgentRow.Worker(session: session, tabs: tabs).words
                    words = text.isEmpty && source.tab != nil ? "Working" : text
                case .earlier: words = AgentRow.ago(source.tab?.touched ?? now, now: now)
                }
            } else {
                switch part {
                case .asks: words = source.message ?? "Needs you"
                case .working: words = source.message ?? "Working"
                case .earlier:
                    let failed = items[group.lead].terminal == PhantomTerminals.State.failed.rawValue
                    words = failed ? "Couldn’t finish" : "Done"
                }
            }
            return AgentRow.Line(part: part, session: source.session, tab: source.tab, tabs: tabs, words: words)
        }
    }
}
#endif
