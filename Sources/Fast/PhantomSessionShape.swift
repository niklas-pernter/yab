#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A row shares one invalidation flag. A parked or moved tab can retain an
/// old flag without keeping the browser, its other tabs or a snapshot alive.
@MainActor
final class PhantomShapeWatch {
    var dirty = false

    func addressChanged(from old: URL?, to new: URL?, pinned: Bool) {
        guard !dirty else { return }
        let before = old.map { Session.writes($0, pinned: pinned) || TerminalPage.isTerminal($0) } ?? false
        let after = new.map { Session.writes($0, pinned: pinned) || TerminalPage.isTerminal($0) } ?? false
        if before != after { dirty = true }
    }
}

/// The primary window checks this on every switch. Only a change to the
/// saved row can move a write ahead of the ordinary metadata debounce.
@MainActor
final class PhantomSessionShape {
    private final class Storage {
        let pointer = phantom_shape_new()!
        deinit { phantom_shape_free(pointer) }
    }

    private let storage = Storage()
    private var watch: PhantomShapeWatch?
    private var members: [PhantomShapeMember] = []
    private var pins: [UInt8] = []
    private var changed = false
    private(set) var scans = 0

    func invalidate() {
        watch?.dirty = true
        watch = nil
    }

    func differs(_ tabs: [Tab]) -> Bool {
        if watch?.dirty == false { return changed }
        refresh(tabs, save: false)
        return changed
    }

    func record(_ tabs: [Tab]) {
        if watch?.dirty != false {
            refresh(tabs, save: true)
        } else if changed {
            compare(save: true)
        }
    }

    private func refresh(_ tabs: [Tab], save: Bool) {
        scans &+= 1
        let current = PhantomShapeWatch()
        watch = current
        members.removeAll(keepingCapacity: true)
        members.reserveCapacity(tabs.count)
        pins.removeAll(keepingCapacity: true)
        for tab in tabs where !tab.shy {
            // A tab may move while a different window still has its row.
            // Make that window recheck membership before using its cache.
            if tab.shapeWatch !== current {
                tab.shapeWatch?.dirty = true
                tab.shapeWatch = current
            }
            guard !tab.bench, let url = tab.pending ?? tab.address,
                  Session.writes(url, pinned: tab.pin != nil) || TerminalPage.isTerminal(url) else { continue }
            if let label = tab.pin, !label.isEmpty {
                // Swift compares strings by canonical equivalence.
                pins.append(contentsOf: label.precomposedStringWithCanonicalMapping.utf8)
            }
            members.append(PhantomShapeMember(id: PhantomID(bytes: tab.id.uuid),
                                              pin_end: pins.count, kept: tab.kept))
        }
        compare(save: save)
    }

    private func compare(save: Bool) {
        let different = phantom_shape_check(storage.pointer, members, members.count, pins, pins.count, save)
        changed = !save && different
    }
}
#endif
