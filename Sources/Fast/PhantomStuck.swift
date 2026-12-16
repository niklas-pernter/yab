#if PHANTOM_RUST
import Foundation
import PhantomTabs

enum PhantomStuck {
    /// Store samples in the representation used by the existing rolling
    /// CPU window so a tick can lend that storage without converting it.
    struct CPU {
        private var samples: [PhantomSample] = []

        mutating func overloaded(now: TimeInterval, cpu: Double, window: TimeInterval, share: Double) -> Bool {
            samples.append(PhantomSample(time: now, cpu: cpu))
            var drop = 0
            let result = phantom_overloaded(samples, samples.count, window, share, &drop)
            if drop > 0 { samples.removeFirst(drop) }
            return result
        }
    }

    enum Reply: UInt8 { case ignored, started, answered, retry, judge, canceled }

    struct Probe {
        private var state = PhantomStuckProbe()
        var asking: Bool { state.asking }
        var strikes: Int { state.strikes }

        mutating func begin() -> UUID? {
            let id = UUID()
            var token = PhantomID(bytes: id.uuid)
            return phantom_stuck_probe(&state, &token, 0, true, 0, 0, 0) == Reply.started.rawValue ? id : nil
        }

        mutating func answer(_ id: UUID, current: Bool) -> Reply {
            var token = PhantomID(bytes: id.uuid)
            return Reply(rawValue: phantom_stuck_probe(&state, &token, 1, current, 0, 0, 0)) ?? .ignored
        }

        mutating func timeout(_ id: UUID, current: Bool, elapsed: TimeInterval,
                              patience: TimeInterval, limit: Int) -> Reply {
            var token = PhantomID(bytes: id.uuid)
            return Reply(rawValue: phantom_stuck_probe(&state, &token, 2, current, elapsed, patience, limit)) ?? .ignored
        }
    }

    static func window(dev: Bool, visible: Bool, page: Bool, dialog: Bool, process: Bool,
                       gpu: Bool, reuse: Bool) -> (skip: String?, sample: Bool) {
        let facts = PhantomStuckWindow(dev: dev, visible: visible, page: page, dialog: dialog,
                                       process: process, gpu: gpu, reuse: reuse)
        switch phantom_stuck_window(facts) {
        case 0: return (nil, false)
        case 1: return ("Developer Tools", false)
        case 2: return ("window not on screen", false)
        case 3: return ("no page", false)
        case 4: return ("the page's dialog", false)
        case 5: return ("no page process", false)
        case 6: return ("no GPU process", false)
        case 7: return (nil, true)
        default: return ("no page", false)
        }
    }

    enum Front: UInt8 { case invalid, spinning, working, cooldown, checkMedia }

    static func front(span: TimeInterval, pageCPU: Double, gpuCPU: Double, waiting: Double,
                      sinceEnd: TimeInterval?, rest: TimeInterval) -> (action: Front, page: Double, gpu: Double) {
        let result = phantom_stuck_front(span, pageCPU, gpuCPU, waiting, sinceEnd ?? .infinity, rest)
        return (Front(rawValue: result.action) ?? .invalid, result.page, result.gpu)
    }

    enum Memory: UInt8 { case keep, checkPages, history, checkWorkers, checkLoading, sleep, reload, stop }

    /// Read reload history and perform expensive native checks only for
    /// groups over budget. A native veto is final even at high pressure.
    static func memory(bytes: UInt64, limit: UInt64, worker: Bool,
                       reloaded: () -> TimeInterval?, allows: (Memory) -> Bool) -> Memory {
        var age = TimeInterval.infinity
        func plan(history: Bool, safe: Bool? = nil) -> Memory {
            let code = phantom_stuck_memory(bytes, limit, worker, history, age, safe != nil, safe == true)
            return Memory(rawValue: code) ?? .keep
        }
        var step = plan(history: false)
        if step == .history {
            age = reloaded() ?? .infinity
            step = plan(history: true)
        }
        switch step {
        case .checkPages, .checkWorkers, .checkLoading: return plan(history: true, safe: allows(step))
        default: return .keep
        }
    }
}
#endif
