#if PHANTOM_RUST
import Foundation
import PhantomTabs

struct PhantomProgress {
    private var meter = PhantomMeter()

    // The owner serializes these calls under its existing transfer lock.
    mutating func pass(now: TimeInterval, every: TimeInterval, received: Int64, total: Int64) -> Bool {
        phantom_progress(&meter, now, every, received, total)
    }
}

enum PhantomServices {
    static func crashes(_ history: [TimeInterval], now: TimeInterval, window: TimeInterval,
                        limit: Int) -> [TimeInterval] {
        var times = history
        times.append(now)
        let n = phantom_crashes(&times, history.count + 1, now, window, limit)
        times.removeSubrange(n...)
        return times
    }

    static func overloaded(_ history: inout [(at: Date, cpu: Double)], window: TimeInterval,
                           share: Double) -> Bool {
        let samples = history.map { PhantomSample(time: $0.at.timeIntervalSinceReferenceDate, cpu: $0.cpu) }
        var drop = 0
        let result = phantom_overloaded(samples, samples.count, window, share, &drop)
        if drop > 0 { history.removeFirst(drop) }
        return result
    }

    /// Byte offsets stay inside the input's UTF-8 borrow. Do not merge
    /// lists before identifying which may supply trusted redirects.
    static func filterLines(_ source: String, visit: (String, Bool, Bool) -> Void) {
        var text = source
        text.withUTF8 { bytes in
            var lines = [PhantomLine](repeating: PhantomLine(), count: 512)
            var cursor = 0
            while cursor < bytes.count {
                let capacity = lines.count
                let count = phantom_filters(bytes.baseAddress, bytes.count, &lines, capacity, &cursor)
                for record in lines.prefix(count) {
                    let span = record.start..<(record.start + record.length)
                    visit(String(decoding: bytes[span], as: UTF8.self), record.badfilter, record.skip)
                }
            }
        }
    }
}
#endif
