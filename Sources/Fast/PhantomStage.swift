#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Only identities, monotonic times and presentation flags cross here.
/// View ownership and the media and privacy checks stay on the stage.
@MainActor
enum PhantomStage {
    @MainActor
    final class Openings {
        private final class Storage {
            let pointer = phantom_stage_openings_new()!
            deinit { phantom_stage_openings_free(pointer) }
        }

        private let storage = Storage()

        func mark(_ owner: UUID, now: TimeInterval) {
            phantom_stage_openings_mark(storage.pointer, PhantomID(bytes: owner.uuid), now)
        }

        func check(_ owner: UUID?, now: TimeInterval, consume: Bool) -> Bool {
            guard let owner else { return phantom_stage_openings_check(storage.pointer, nil, now, consume) }
            var id = PhantomID(bytes: owner.uuid)
            return phantom_stage_openings_check(storage.pointer, &id, now, consume)
        }

        /// StageOpeningOwnershipTests save and restore all windows' markers
        /// synchronously. The live presentation path never copies the set.
        var snapshot: [UUID: TimeInterval] {
            get {
                let count = phantom_stage_openings_copy(storage.pointer, nil, 0)
                var row = [PhantomStageOpening](repeating: PhantomStageOpening(), count: count)
                guard phantom_stage_openings_copy(storage.pointer, &row, count) == count else { return [:] }
                return Dictionary(uniqueKeysWithValues: row.map { (UUID(uuid: $0.id.bytes), $0.time) })
            }
            set {
                let row = newValue.map { PhantomStageOpening(id: PhantomID(bytes: $0.key.uuid), time: $0.value) }
                phantom_stage_openings_restore(storage.pointer, row, row.count)
            }
        }
    }

    struct Clock {
        private var state = PhantomStageClock()

        mutating func moved(now: TimeInterval, delay: TimeInterval) -> TimeInterval? {
            let next = phantom_stage_refresh(&state, now, delay, false, false)
            return next.wait > 0 ? next.wait : nil
        }

        mutating func fire(now: TimeInterval, ready: Bool) -> (wait: TimeInterval, capture: Bool) {
            let next = phantom_stage_refresh(&state, now, 0, true, ready)
            return (next.wait, next.capture)
        }
    }

    static func allowsStill(held: Bool, previewing: Bool, device: Bool, away: Bool, delta: CGSize) -> Bool {
        phantom_stage_still(held, previewing, device, away, Double(delta.width), Double(delta.height))
    }

    static func ready(_ tab: Tab) -> Bool {
        phantom_stage_switch(PhantomStageTarget(asleep: tab.asleep, blank: tab.isBlank, gone: tab.gone,
                                                floating: tab.floating, device: tab.device != nil, failed: tab.failure != nil,
                                                untrusted: tab.untrusted != nil, covered: tab.cover != nil))
    }

    static func plan(opening: Bool, still: Bool, leaving: Bool, webKit: Bool, chromium: Bool) -> PhantomStagePlan {
        phantom_stage_plan(opening, still, leaving, webKit, chromium)
    }
}
#endif
