#if PHANTOM_RUST
import Foundation
import PhantomTabs
import SwiftTerm

/// The session owns the PTY and displayed values. Rust borrows title
/// and process buffers only for the duration of a call.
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

    static func titleClass(_ value: UInt32) -> UInt8 {
        switch Unicode.Scalar(value)?.properties.generalCategory {
        case .format, .control: return 1
        case .otherSymbol: return 2
        default: return 0
        }
    }

    static func cleanTitle(_ text: String) -> String {
        if text.isEmpty { return "" }
        var input = text
        return input.withUTF8 { bytes in
            String(unsafeUninitializedCapacity: bytes.count) { output in
                phantom_clean_title(bytes.baseAddress, bytes.count, output.baseAddress) { value in
                    PhantomTerminals.titleClass(value)
                }
            }
        }
    }

    static func foreground(previous: pid_t, shell: pid_t, group: pid_t) -> PhantomForeground {
        phantom_foreground(previous, shell, group)
    }

    static func changedFolder(_ path: UnsafeRawBufferPointer, matching current: String) -> String? {
        var previous = current
        let size = previous.withUTF8 { bytes in
            phantom_watch_directory(path.baseAddress, path.count, bytes.baseAddress, bytes.count)
        }
        guard size >= 0 else { return nil }
        return String(decoding: path.prefix(size), as: UTF8.self)
    }

    static func program(_ arguments: consuming [UInt8]) -> (command: String, agent: String?) {
        arguments.withUnsafeMutableBufferPointer { bytes in
            let parsed = phantom_program(bytes.baseAddress, bytes.count)
            let agent: String?
            switch parsed.agent {
            case 1: agent = "claude"
            case 2: agent = "codex"
            case 3: agent = "gemini"
            case 4: agent = "agy"
            default: agent = nil
            }
            return (String(decoding: bytes.prefix(parsed.length), as: UTF8.self), agent)
        }
    }

    static func lead(_ codes: [UInt8]) -> Int? {
        let index = phantom_lead(codes, codes.count)
        return codes.indices.contains(index) ? index : nil
    }

    // Status snapshots are bounded at 256 records. The same scratch space
    // works for workspace tabs without retaining a second array of states.
    private static func lead(count: Int, state: (Int) -> State) -> Int? {
        guard count > 0 else { return nil }
        return withUnsafeTemporaryAllocation(of: UInt8.self, capacity: count) { codes in
            for i in 0..<count { codes[i] = state(i).rawValue }
            let index = phantom_lead(codes.baseAddress, count)
            return index < count ? index : nil
        }
    }

    static func lead(in records: [TerminalProgramStatus]) -> TerminalProgramStatus? {
        if records.count <= 1 { return records.first }
        let index = lead(count: records.count) { State(records[$0].state) }
        return index.map { records[$0] }
    }

    static func indicator(previous: State, current: State, active: Bool, running: Bool, unseen: Bool) -> PhantomIndicator {
        phantom_indicator(previous.rawValue, current.rawValue, active, running, unseen)
    }

    // Resolve the live window only if the transition can leave an unseen
    // result. A working or blocked report alone never needs that walk.
    static func needsVisit(previous: State, current: State, running: Bool, unseen: Bool,
                           inFront: @autoclosure () -> Bool) -> Bool {
        let pending = indicator(previous: previous, current: current,
                                active: false, running: running, unseen: unseen).unseen
        return pending && !inFront()
    }

    static func pose(_ status: TerminalProgramStatusState?, running: Bool, unseen: Bool) -> FacePose? {
        let state = status.map(State.init) ?? .absent
        let result = indicator(previous: state, current: state, active: false, running: running, unseen: unseen)
        return face(result.state)
    }

    static func face(_ value: UInt8) -> FacePose? {
        switch State(rawValue: value) {
        case .blocked: return .hand
        case .failed: return .stuck
        case .working: return .think
        case .done: return .done
        default: return nil
        }
    }

    @MainActor private static func navigationRow(_ spaces: [Space], current: UUID) -> [PhantomSpace] {
        spaces.map { space in
            PhantomSpace(first: space.id == Space.firstID, terminal: space.isTerminal,
                         workspace: space.workspace == true, current: space.id == current)
        }
    }

    @MainActor static func neighbor(_ spaces: [Space], closing index: Int) -> UUID? {
        guard spaces.indices.contains(index) else { return nil }
        let row = navigationRow(spaces, current: spaces[index].id)
        let slot = phantom_space_neighbor(row, row.count, index)
        return spaces.indices.contains(slot) ? spaces[slot].id : nil
    }

    @MainActor static func workspaceDrop(_ spaces: [Space], moving id: UUID, to index: Int) -> Int? {
        guard index >= 0 else { return nil }
        let row = navigationRow(spaces, current: id)
        let slot = phantom_workspace_drop(row, row.count, index)
        return spaces.indices.contains(slot) ? slot : nil
    }

    @MainActor static func order(_ spaces: [Space], current: UUID, enabled: Bool, terminal: Bool, mail: Bool,
                                 mailAt: Int, pages: Bool, skip: Bool) -> [Space] {
        let row = navigationRow(spaces, current: current)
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
        let index = lead(count: tabs.count) { State(pose: tabs[$0].terminal?.pose) }
        return index.map { tabs[$0] }
    }
}
#endif
