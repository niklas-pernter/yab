#if PHANTOM_RUST
import Foundation
import PhantomTabs
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomSuspensionTests {
    @Test func aShellBehindAPageCannotBeWaived() {
        // An active shell remains attached even if its tab now has a
        // regular WebKit page. The policy must not ask the page for a draft.
        var facts = PhantomSleepActivity()
        facts.page = true
        facts.front = true
        facts.loading = true
        facts.terminal = true
        facts.skip_front = true
        facts.skip_loading = true
        facts.skip_pin = true
        facts.skip_kept = true
        facts.skip_notices = true
        facts.skip_site = true
        facts.skip_bench = true
        #expect(phantom_sleep_guard(&facts) == 5)
        facts.sweep = true
        #expect(phantom_sleep_guard(&facts) == 5)
        facts.terminal = false
        #expect(phantom_sleep_guard(&facts) == 25)
    }

    @Test func nativeChecksPrecedeWaivablePreferences() {
        var facts = PhantomSleepActivity()
        facts.page = true
        facts.pin = true
        facts.kept = true
        facts.chromium = true
        #expect(phantom_sleep_guard(&facts) == 25)
        facts.captured = true
        facts.screen = true
        #expect(phantom_sleep_guard(&facts) == 13)
        facts.screen = false
        #expect(phantom_sleep_guard(&facts) == 26)
        facts.children_checked = true
        #expect(phantom_sleep_guard(&facts) == 27)
        facts.activity_checked = true
        #expect(phantom_sleep_guard(&facts) == 20)
        facts.skip_pin = true
        #expect(phantom_sleep_guard(&facts) == 21)
        facts.folder_placed = true
        #expect(phantom_sleep_guard(&facts) == 28)
        facts.site_checked = true
        #expect(phantom_sleep_guard(&facts) == 29)
        facts.notices_checked = true
        #expect(phantom_sleep_guard(&facts) == 0)
    }

    @Test func manualRequestAppliesOnlyToTheOriginalVisit() throws {
        try #require(Store.testing)
        let browser = Browser(windowID: UUID())
        let tab = Tab(later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        defer { tab.close(); browser.letGo() }
        let visits = tab.visits
        func check(manual: Bool) -> PhantomSleepPolicy.Visit {
            PhantomSleepPolicy.visit(in: browser, tab: tab, page: nil, revision: tab.engineNavigationRevision,
                                     idle: false, manual: manual, front: true, visits: visits)
        }
        #expect(check(manual: true) == .manualFront)
        #expect(check(manual: false) == .current)
        tab.visits += 1
        #expect(check(manual: true) == .current)
        #expect(check(manual: false) == .returned)
    }

    @Test func draftAndUrgencyChooseDifferentNativeActions() {
        #expect(PhantomSleepPolicy.reply(typed: true, draft: false, urgent: true, deaf: true) == .draft)
        #expect(PhantomSleepPolicy.reply(typed: nil, draft: true, urgent: true, deaf: false) == .draft)
        #expect(PhantomSleepPolicy.reply(typed: nil, draft: false, urgent: false, deaf: false) == .timeout)
        #expect(PhantomSleepPolicy.reply(typed: nil, draft: false, urgent: true, deaf: false) == .unresponsive)
        #expect(PhantomSleepPolicy.reply(typed: false, draft: true, urgent: true, deaf: false) == .discard)
        #expect(PhantomSleepPolicy.reply(typed: false, draft: true, urgent: false, deaf: false) == .snapshot)
    }
}
#endif
