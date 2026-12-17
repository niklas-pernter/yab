#if PHANTOM_RUST
import AppKit
import PhantomTabs
import QuartzCore

/// One outstanding DOM read. Keep a timeout only when an unanswered
/// request is blocking a newer read. Navigation retires both.
@MainActor
final class PhantomToneProbe {
    private var state = PhantomPageProbe()
    private var retry: Task<Void, Never>?

    func reset() {
        retry?.cancel()
        retry = nil
        _ = phantom_page_probe(&state, 0, 0, 0, false, false)
    }

    func begin(fresh: Bool, confirming: Bool, tab: Tab) -> PhantomPageProbePlan? {
        let plan = phantom_page_probe(&state, 1, 0, CACurrentMediaTime(), fresh, confirming)
        guard plan.ticket != 0 else { return nil }
        retry?.cancel()
        retry = nil
        if plan.retry_after > 0 {
            retry = Task { [weak self, weak tab] in
                do { try await Task.sleep(for: .seconds(plan.retry_after)) } catch { return }
                guard let self, let tab, !Task.isCancelled else { return }
                _ = self.finish(plan.ticket, tab: tab, expired: true)
            }
            return nil
        }
        return plan
    }

    func finish(_ ticket: UInt64, tab: Tab, expired: Bool = false) -> Bool {
        let next = phantom_page_probe(&state, expired ? 3 : 2, ticket, CACurrentMediaTime(), false, false)
        if next.again {
            retry?.cancel()
            retry = nil
            tab.retone(fresh: next.fresh, confirming: next.confirming)
        }
        return next.accept
    }
}

/// Decorative snapshots have no external callers waiting for a reply. Each
/// page holds just the newest pending shot of each kind. A tab preview can
/// take precedence before WebKit loses the page's backing surface.
@MainActor
final class PhantomPageSamples {
    typealias Reply = @MainActor (NSImage?, Error?) -> Void
    private struct Request {
        var shot: PageShot
        let reply: Reply
    }
    private var waiting: [UInt8: Request] = [:]
    private var state = PhantomSampleState()

    func reset(hidden: Bool = false) {
        waiting.removeAll(keepingCapacity: true)
        _ = phantom_page_sample(&state, hidden ? 5 : 4, 0, CACurrentMediaTime())
    }

    func preview() -> UInt64 {
        phantom_page_sample(&state, 3, 0, CACurrentMediaTime()).ticket
    }

    func finishedPreview(_ page: PageView, ticket: UInt64) {
        let plan = phantom_page_sample(&state, 0, ticket, CACurrentMediaTime())
        start(plan, page: page)
    }

    func submit(_ shot: PageShot, color: Bool, page: PageView, reply: @escaping Reply) {
        let kind: UInt8 = color ? 2 : 1
        var latest = shot
        if waiting[kind]?.shot.afterUpdates == true { latest.afterUpdates = true }
        waiting[kind] = Request(shot: latest, reply: reply)
        let plan = phantom_page_sample(&state, kind, 0, CACurrentMediaTime())
        start(plan, page: page)
    }

    private func start(_ plan: PhantomSamplePlan, page: PageView) {
        guard plan.start != 0, let request = waiting.removeValue(forKey: plan.start) else { return }
        guard page.window != nil else { reset(); return }
        page.snapshot(request.shot) { [weak self, weak page] image, error in
            guard let self, let page else { return }
            let next = phantom_page_sample(&self.state, 0, plan.ticket, CACurrentMediaTime())
            self.start(next, page: page)
            if next.accept { request.reply(image, error) }
        }
    }
}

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
