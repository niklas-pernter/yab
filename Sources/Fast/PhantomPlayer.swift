#if PHANTOM_RUST
import Foundation
import PhantomTabs
import QuartzCore

/// Rust tracks playback in a window. Native artwork, titles, tabs and
/// playback controls stay here, including those in a parked space.
@MainActor
final class PhantomPlayer {
    static let rules = phantom_player_rules()
    private let handle = phantom_player_new()!
    private var media: [PhantomPlayerMedia] = []
    private var tabs: [Tab?] = []
    private var wake: DispatchWorkItem?
    private var wakeAt = Double.infinity

    deinit { phantom_player_free(handle) }

    func heard(_ tab: Tab, now: Double, restart: Bool = false) {
        let tune = tab.tune
        phantom_player_heard(handle, PhantomID(bytes: tab.id.uuid), now,
                             tune?.named == true && tune?.playing == true, restart)
    }

    func promote(_ other: Player.Other) {
        phantom_player_promote(handle, PhantomID(bytes: other.tab.uuid), other.tune.playing)
    }

    struct Update {
        let clear: Bool
        let face: Player.Face?
        let deadline: Double
    }

    func plan(in browser: Browser, current: Tab.ID?, now: Double, immediate: Bool) -> Update {
        var count = 0
        let sources = phantom_player_sources(handle, &count)
        // In an idle window, even a split change needs no tab lookup.
        let active = count == 0 ? nil : browser.active
        let partner = active.flatMap { browser.partner(of: $0) }
        media.removeAll(keepingCapacity: true)
        defer { tabs.removeAll(keepingCapacity: true) }
        for source in UnsafeBufferPointer(start: sources, count: count) {
            let id = UUID(uuid: source.id.bytes)
            let tab = browser.tabAnywhere(id: id)
            tabs.append(tab)
            let tune = tab?.tune
            media.append(PhantomPlayerMedia(duration: tune?.duration ?? 0, present: tab != nil,
                                            named: tune?.named == true, playing: tune?.playing == true,
                                            live: tune?.live == true, loops: tune?.loops == true,
                                            cover: tune?.cover != nil, visible: id == active?.id || id == partner?.id,
                                            elsewhere: tab.map { Player.elsewhere($0) } ?? false))
        }
        let stage = PhantomPlayerStage(face: current.map { PhantomID(bytes: $0.uuid) } ?? PhantomID(),
                                       now: now, showing: current != nil, immediate: immediate)
        let plan = phantom_player_plan(handle, media, count, stage)
        let order = UnsafeBufferPointer(start: plan.order, count: plan.count)
        guard let first = order.first, let lead = tabs[first], let tune = lead.tune else {
            return Update(clear: plan.clear, face: nil, deadline: plan.deadline)
        }
        let others = order.dropFirst().compactMap { slot -> Player.Other? in
            guard let tab = tabs[slot], let tune = tab.tune else { return nil }
            return Player.Other(tab: tab.id, tune: tune)
        }
        let face = Player.Face(tab: lead.id, tune: tune, others: others)
        return Update(clear: plan.clear, face: face, deadline: plan.deadline)
    }

    /// One wake for the earliest reveal, handoff or expiry. Metadata-only
    /// updates normally keep the same deadline, including an idle window.
    func schedule(_ deadline: Double, for player: Player) {
        guard wakeAt != deadline else { return }
        wake?.cancel()
        wake = nil
        wakeAt = deadline
        guard deadline.isFinite else { return }
        let item = DispatchWorkItem { [weak self, weak player] in
            guard let self, self.wakeAt == deadline else { return }
            self.wake = nil
            self.wakeAt = .infinity
            player?.restage()
        }
        wake = item
        DispatchQueue.main.asyncAfter(deadline: .now() + max(0, deadline - CACurrentMediaTime()), execute: item)
    }
}
#endif
