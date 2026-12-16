#if PHANTOM_RUST
import Foundation
import PhantomTabs
import WebKit

/// A single probe cycle. Rebuild from the live page when an asynchronous
/// draft or snapshot returns. Rust requests only the checks still needed.
@MainActor
enum PhantomSleepPolicy {
    enum Reply: UInt8 { case draft, timeout, unresponsive, discard, snapshot }
    enum Visit: UInt8 { case current, changed, manualFront, returned }

    private static let reasons = [
        "", "on screen", "on screen, beside the tab in front", "blank", "already asleep",
        "terminal session", "no page", "still loading", "playing sound", "played sound a moment ago",
        "its video is out", "its video is in picture in picture", "its document is out", "on a call",
        "downloading", "answering", "the page on screen came from it", "a window it opened is still open",
        "page activity unavailable", "a bench tab", "pinned", "kept", "a site kept awake", "may send notifications"
    ]

    static func reason(in browser: Browser, tab: Tab, agentReload: Bool = false,
                       waiving: Set<String> = [], sweep: Bool = false) -> String? {
        var facts = PhantomSleepActivity()
        let page = tab.builtPage
        facts.front = tab.id == browser.activeID
        facts.split = browser.stagePair?.contains(tab.id) == true
        facts.blank = tab.isBlank
        facts.asleep = tab.asleep
        // SwiftTerm owns the shell independently of its blank WebKit
        // backing page. A different document in front of that shell
        // still needs its live Back route to the terminal.
        facts.terminal = tab.terminalSession != nil && !TerminalPage.isTerminal(tab.pending ?? tab.address)
        facts.page = page != nil
        facts.loading = tab.loading
        facts.audio = tab.noisy
        facts.since_audio = tab.heardAt.map { Date().timeIntervalSince($0) } ?? .infinity
        facts.audio_grace = Browser.heardGrace
        facts.floating = tab.floating || browser.floating == tab.id
        facts.pip = tab.pictureInPicture
        facts.document = tab.documentPiP.showing
        facts.chromium = page?.engine == .chromium
        facts.bench = tab.bench
        facts.worker = agentReload && tab.worker != nil
        facts.agent_reload = agentReload
        facts.pin = tab.pin != nil
        facts.kept = tab.kept
        facts.folder_placed = tab.kept && tab.placedByFolder
        facts.sweep = sweep
        if !waiving.isEmpty {
            facts.skip_front = waiving.contains("on screen")
            facts.skip_loading = waiving.contains("still loading")
            facts.skip_bench = waiving.contains("a bench tab")
            facts.skip_pin = waiving.contains("pinned")
            facts.skip_kept = waiving.contains("kept")
            facts.skip_site = waiving.contains("a site kept awake")
            facts.skip_notices = waiving.contains("may send notifications")
        }
        while true {
            let step = Int(phantom_sleep_guard(&facts))
            switch step {
            case 0: return nil
            case 25:
                guard let page else { return "no page" }
                let capture = page.captureStatus
                facts.camera = capture.camera != .none
                facts.microphone = capture.microphone != .none
                facts.screen = capture.screen != .none
                facts.downloading = browser.downloading.contains { $0.page === page }
                facts.answering = tab.chatBusy != nil
                facts.opener = browser.active?.opener == tab.id
                facts.captured = true
            case 26:
                let opened: (Tab) -> Bool = { $0.opener == tab.id && $0.waits(for: tab) }
                facts.waiting = browser.browserCore.waitingChild(of: tab.id, in: browser.tabs, matches: opened)
                    || browser.outside.contains(where: opened)
                facts.children_checked = true
            case 27:
                facts.unavailable = (page as? any PageSleepActivity)?.sleepActivityUnavailable != false
                if facts.unavailable { Browser.noteUnavailableActivity() }
                facts.activity_checked = true
            case 28:
                facts.site = AwakeSites.shared.keeps(tab.address)
                facts.site_checked = true
            case 29:
                facts.notices = SiteNotices.allowed(tab)
                facts.notices_checked = true
            default:
                return reasons.indices.contains(step) ? reasons[step] : "page activity unavailable"
            }
        }
    }

    static func reply(typed: Bool?, draft: Bool, urgent: Bool, deaf: Bool) -> Reply {
        Reply(rawValue: phantom_sleep_reply(typed.map { $0 ? 2 : 1 } ?? 0, draft, urgent, deaf)) ?? .draft
    }

    static func visit(in browser: Browser, tab: Tab, page: (any PageHandle)?, revision: Int,
                      idle: Bool, manual: Bool, front: Bool, visits: Int) -> Visit {
        let owner = tab.delegate as? Browser
        let state = PhantomSleepVisit(moved: owner != nil && owner !== browser, gone: tab.gone,
                                     same_page: page == nil || tab.builtPage === page,
                                     same_document: (!idle && page == nil) || revision == tab.engineNavigationRevision,
                                     idle: idle, stopped: browser.stoppedWatching, enabled: browser.prefs.sleepsTabs,
                                     revisited: tab.revisited, manual: manual, requested_front: front,
                                     same_visit: visits == tab.visits)
        return Visit(rawValue: phantom_sleep_visit(state)) ?? .changed
    }
}
#endif
