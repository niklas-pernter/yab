#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomPageActivationTests {
    @Test func redirectsAndCancellationSkipLaterNativeQueries() {
        var queries: [String] = []
        func read(_ field: String, _ value: Bool) -> Bool {
            queries.append(field)
            return value
        }
        func pick(_ mail: Bool, _ current: Bool) -> PhantomPageActivation.Pick {
            PhantomPageActivation.pick(mail: mail, current: read("current", current),
                                       pending: read("pending", true), asleep: read("asleep", true))
        }
        #expect(pick(true, true) == .mail)
        #expect(queries.isEmpty)
        #expect(pick(false, true) == .cancel)
        #expect(queries == ["current", "pending"])
        queries.removeAll()
        #expect(pick(false, false) == .handoff)
        #expect(queries == ["current", "asleep"])
    }

    @Test func explicitDelayAndPowerSavingsAvoidEngineAndPageProbes() {
        var probes = 0
        func probe() -> Bool {
            probes += 1
            return true
        }
        let override = PhantomPageActivation.delay(initial: false, fast: probe(), override: 0.0)
        let hidden = PhantomPageActivation.renew(hidden: true, saving: probe(), reaching: probe())
        let saving = PhantomPageActivation.renew(hidden: false, saving: true, reaching: probe())
        #expect(override == 0 && hidden.discard && saving.discard)
        #expect(probes == 0)
        let retry = PhantomPageActivation.renew(hidden: false, saving: false, reaching: probe())
        #expect(retry.retry == 0.5 && !retry.discard)
        #expect(probes == 1)
        #expect(PhantomPageActivation.delay(initial: true, fast: false) == 1)
        #expect(PhantomPageActivation.delay(initial: false, fast: true) == 0.25)
    }

    @Test func terminalAndLocalPagesNeverBorrowAWebProcess() {
        #expect(!PhantomPageActivation.canBorrow(TerminalPage.url))
        #expect(!PhantomPageActivation.canBorrow(URL(fileURLWithPath: "/example.html")))
        #expect(PhantomPageActivation.canBorrow(URL(string: "HtTpS://activate.test")!))
        #expect(PhantomPageActivation.canTake(URL(string: "https://activate.test")!))
    }

    @Test func selectingAnAlreadyActiveSleepingShellDoesNotWakeIt() throws {
        try #require(Store.testing && Store.unitTests)
        let window = UUID(), browser = Browser(windowID: window)
        let shell = Tab(later: .nonPersistent(), factory: .webKitOnly)
        shell.restore(url: TerminalPage.url, title: "Shell")
        browser.prepare(shell)
        browser.lay([shell])
        browser.activeID = shell.id
        defer {
            browser.letGo()
            Session.settle()
            let suffix = browser.spaceID == Space.firstID ? "" : "-\(browser.spaceID.uuidString)"
            try? FileManager.default.removeItem(at: Store.file("session-window-\(window.uuidString)\(suffix).json"))
            Store.settings.removeObject(forKey: "window.\(window.uuidString).space")
        }
        browser.select(shell)
        #expect(browser.active === shell && shell.asleep && !shell.gone)
        #expect(shell.terminalSession == nil && shell.builtPage == nil)
    }
}
#endif
