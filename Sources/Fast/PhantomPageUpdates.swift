#if PHANTOM_RUST
import AppKit
import PhantomTabs
import QuartzCore

/// The policy consumes monotonic times and premultiplied sRGB samples.
/// ColorSync, page ownership and the native snapshot stay with the host.
struct PhantomPageUpdates {
    enum Event: UInt8 { case wake, webKit, chromium, scroll, confirm, supersede }
    private var state = PhantomPageUpdateState()

    mutating func update(_ event: Event, at now: Double) -> PhantomPageUpdate {
        phantom_page_update(&state, event.rawValue, now)
    }

    static func lightness(_ bytes: [UInt8]) -> CGFloat? {
        let light = phantom_page_lightness(bytes, bytes.count)
        return light.isFinite ? CGFloat(light) : nil
    }

    static func tone(_ bytes: [UInt8], width: Int, height: Int) -> NSColor? {
        guard width > 0, height > 0 else { return nil }
        let color = phantom_page_tone(bytes, bytes.count, width, height)
        guard color.valid else { return nil }
        return NSColor(srgbRed: color.red, green: color.green, blue: color.blue, alpha: 1)
    }
}

/// At most one native wake for a tab, even across successive pushState
/// events, scroll bursts and a pending confirmation of a sampled color.
@MainActor
final class PhantomPageReads {
    private var updates = PhantomPageUpdates()
    private var timer: DispatchSourceTimer?
    private var armed = Double.infinity
    private var current: (() -> Bool)?
    private let paint: (_ arrival: Bool, _ confirmed: Bool) -> Void

    init(paint: @escaping (Bool, Bool) -> Void) { self.paint = paint }

    deinit { timer?.cancel() }

    func confirm(whileCurrent valid: @escaping () -> Bool) {
        current = valid
        update(.confirm)
    }

    func supersede() {
        guard current != nil else { return }
        current = nil
        update(.supersede)
    }

    func update(_ event: PhantomPageUpdates.Event) {
        let now = CACurrentMediaTime()
        let plan = updates.update(event, at: now)
        // Rearm even after a slightly early timer delivery. Repeated
        // scrolling leaves the existing wake untouched.
        if event == .wake || plan.deadline != armed {
            armed = plan.deadline
            if armed.isFinite {
                if timer == nil {
                    let source = DispatchSource.makeTimerSource(queue: .main)
                    source.setEventHandler { [weak self] in
                        MainActor.assumeIsolated { self?.update(.wake) }
                    }
                    self.timer = source
                    source.resume()
                }
                timer?.schedule(deadline: .now() + max(0, armed - now))
            } else {
                timer?.cancel()
                timer = nil
            }
        }
        let confirmed = plan.confirm && current?() == true
        if plan.confirm { current = nil }
        if plan.arrival || plan.scroll || confirmed { paint(plan.arrival, confirmed) }
    }
}
#endif
