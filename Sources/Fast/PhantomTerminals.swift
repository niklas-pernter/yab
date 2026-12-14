#if PHANTOM_RUST
import Foundation
import PhantomTabs
import SwiftTerm

/// Pass only process group numbers and status codes. Shell I/O, command
/// lines, and titles remain inside the session.
enum PhantomTerminals {
    enum State: UInt8 {
        case absent, blocked, working, done, failed, idle

        init(_ state: TerminalProgramStatusState) {
            switch state {
            case .blocked: self = .blocked
            case .working: self = .working
            case .done: self = .done
            case .error: self = .failed
            case .idle: self = .idle
            }
        }

        init(pose: FacePose?) {
            switch pose {
            case .hand: self = .blocked
            case .stuck: self = .failed
            case .think: self = .working
            case .done: self = .done
            case nil: self = .absent
            default: self = .idle
            }
        }
    }

    static func foreground(previous: pid_t, shell: pid_t, group: pid_t) -> PhantomForeground {
        phantom_foreground(previous, shell, group)
    }

    static func lead(_ codes: [UInt8]) -> Int? {
        let index = phantom_lead(codes, codes.count)
        return codes.indices.contains(index) ? index : nil
    }

    static func lead(in records: [TerminalProgramStatus]) -> TerminalProgramStatus? {
        if records.count <= 1 { return records.first }
        return lead(records.map { State($0.state).rawValue }).map { records[$0] }
    }

    static func indicator(previous: State, current: State, active: Bool, running: Bool, unseen: Bool) -> PhantomIndicator {
        phantom_indicator(previous.rawValue, current.rawValue, active, running, unseen)
    }

    static func pose(_ status: TerminalProgramStatusState?, running: Bool, unseen: Bool) -> FacePose? {
        let state = status.map(State.init) ?? .absent
        let result = indicator(previous: state, current: state, active: false, running: running, unseen: unseen)
        switch State(rawValue: result.state) {
        case .blocked: return .hand
        case .failed: return .stuck
        case .working: return .think
        case .done: return .done
        default: return nil
        }
    }

    @MainActor static func order(_ spaces: [Space], current: UUID, enabled: Bool, terminal: Bool, mail: Bool,
                                 mailAt: Int, pages: Bool, skip: Bool) -> [Space] {
        let row = spaces.map { space in
            PhantomSpace(first: space.id == Space.firstID, terminal: space.isTerminal,
                         workspace: space.workspace == true, current: space.id == current)
        }
        let nav = PhantomNavigation(enabled: enabled, terminal: terminal, mail: mail, pages: pages,
                                    skip: skip, mail_at: max(0, mailAt))
        var slots = [Int](repeating: 0, count: row.count + 1)
        let used = phantom_spaces(row, row.count, nav, &slots)
        return slots.prefix(used).map { $0 == row.count ? .mail : spaces[$0] }
    }

    @MainActor static func transfer(_ tabs: [Tab], pairs: [Pair], active: UUID?, parked: Bool, travels: (Tab) -> Bool)
        -> (moving: [Tab], staying: [Tab], kept: [Pair], split: [Pair], focus: Bool) {
        var row = tabs.map { tab in
            let terminal = TerminalPage.isTerminal(tab.pending ?? tab.address)
            return PhantomTransfer(id: PhantomID(bytes: tab.id.uuid), terminal: terminal, shy: tab.shy,
                                   traveling: terminal && !tab.shy && travels(tab), active: tab.id == active, moving: false)
        }
        var links = pairs.map {
            let pair = PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid))
            return PhantomTransferPair(pair: pair, keep: false, transfer: false)
        }
        let focus = phantom_transfer(&row, tabs.count, &links, pairs.count, parked)
        var moving: [Tab] = [], staying: [Tab] = []
        for i in row.indices {
            if row[i].moving { moving.append(tabs[i]) } else { staying.append(tabs[i]) }
        }
        return (moving, staying, pairs.indices.compactMap { links[$0].keep ? pairs[$0] : nil },
                pairs.indices.compactMap { links[$0].transfer ? pairs[$0] : nil }, focus)
    }

    @MainActor static func loudest(_ tabs: [Tab]) -> Tab? {
        let states = tabs.map { State(pose: $0.terminal?.pose).rawValue }
        return lead(states).map { tabs[$0] }
    }
}
#endif
