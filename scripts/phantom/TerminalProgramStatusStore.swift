// Substituted into SwiftTerm's ProgramStatus.swift only for Phantom.
import Foundation
import PhantomTabs

/// The owning terminal serializes access under its existing lock. Rust
/// maintains the IDs and order. Swift retains the snapshot values so reads
/// and delegate handoffs can share the existing array until the next edit.
final class TerminalProgramStatusStore {
    private let index = phantom_reports_new()!
    private(set) var snapshots: [TerminalProgramStatus] = []
    private(set) var leader = -1

    deinit { phantom_reports_free(index) }

    func snapshot(id: String) -> TerminalProgramStatus? {
        var key = id.utf8.allSatisfy({ $0 < 128 }) ? id : id.precomposedStringWithCanonicalMapping
        let at = key.withUTF8 { phantom_reports_find(index, $0.baseAddress, $0.count) }
        return at >= 0 ? snapshots[at] : nil
    }

    func replace(_ record: TerminalProgramStatus) {
        var id = record.id
        let state: UInt8
        switch record.state {
        case .blocked: state = 1
        case .working: state = 2
        case .done: state = 3
        case .error: state = 4
        case .idle: state = 5
        }
        let edit = id.withUTF8 { phantom_reports_replace(index, $0.baseAddress, $0.count, state, record.app != nil) }
        apply(edit, replacement: record)
    }

    @discardableResult
    func clear(id: String) -> Bool {
        // The parser accepts only ASCII path components. Preserve Swift's
        // canonical comparison for IDs passed directly by the host.
        var key = id.utf8.allSatisfy({ $0 < 128 }) ? id : id.precomposedStringWithCanonicalMapping
        let edit = key.withUTF8 { phantom_reports_clear(index, $0.baseAddress, $0.count, false) }
        return apply(edit)
    }

    @discardableResult
    func removeActiveRecords() -> Bool {
        apply(phantom_reports_clear(index, nil, 0, true))
    }

    @discardableResult
    private func apply(_ edit: PhantomReportEdit, replacement: TerminalProgramStatus? = nil) -> Bool {
        guard edit.accepted else { return false }
        leader = edit.leader
        if let replacement, edit.removals == 1, let last = snapshots.indices.last,
           Int(edit.removed[0]) == last {
            snapshots[last] = replacement
        } else {
            for position in UnsafeBufferPointer(start: edit.removed, count: edit.removals) {
                snapshots.remove(at: Int(position))
            }
            if let replacement { snapshots.append(replacement) }
        }
        for binding in UnsafeBufferPointer(start: edit.bindings, count: edit.changes) {
            let app = binding.provider < 0 ? nil : snapshots[Int(binding.provider)].app
            snapshots[Int(binding.row)].effectiveApp = app
        }
        return edit.removals > 0 || replacement != nil
    }
}
