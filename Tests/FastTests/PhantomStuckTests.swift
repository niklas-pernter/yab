#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomStuckTests {
    private func begin(_ probe: inout PhantomStuck.Probe) throws -> UUID {
        let request = probe.begin()
        return try #require(request)
    }

    @Test func aLateAnswerCannotClearTheNewerProbe() throws {
        var probe = PhantomStuck.Probe()
        let first = try begin(&probe)
        let duplicate = probe.begin()
        #expect(duplicate == nil)
        let retry = probe.timeout(first, current: true, elapsed: 10, patience: 10, limit: 2)
        #expect(retry == .retry && probe.strikes == 1)
        let second = try begin(&probe)
        let stale = probe.answer(first, current: true)
        #expect(stale == .ignored && probe.asking)
        let verdict = probe.timeout(second, current: true, elapsed: 10, patience: 10, limit: 2)
        #expect(verdict == .judge && !probe.asking && probe.strikes == 0)
    }

    @Test func delayedMainThreadAndMovedTabsResetAttempts() throws {
        var probe = PhantomStuck.Probe()
        for valid in [false, true] {
            let first = try begin(&probe)
            _ = probe.timeout(first, current: true, elapsed: 10, patience: 10, limit: 2)
            let second = try begin(&probe)
            let step = probe.timeout(second, current: valid, elapsed: valid ? 11 : 10, patience: 10, limit: 2)
            #expect(step == .canceled && probe.strikes == 0)
        }
    }

    @Test func CPUWindowDropsOldProcessReadingsWithoutAnExtraCharge() {
        var samples = PhantomStuck.CPU()
        func over(_ time: Double, _ cpu: Double) -> Bool {
            samples.overloaded(now: time, cpu: cpu, window: 60, share: 0.25)
        }
        #expect(!over(0, 2))
        #expect(!over(20, 10))
        #expect(over(60, 17))
        #expect(!over(70, 0))
        #expect(!over(80, 2))
        #expect(over(130, 16))
    }

    @Test func onlyIdleValidCountersCanRequestLiveMediaChecks() {
        func front(_ page: Double, _ gpu: Double, _ ago: Double?) -> PhantomStuck.Front {
            PhantomStuck.front(span: 20, pageCPU: page, gpuCPU: gpu, waiting: 0.05, sinceEnd: ago, rest: 300).action
        }
        #expect(front(1, 0, 600) == .spinning)
        #expect(front(0, 1, 600) == .working)
        #expect(front(0, 0, 299) == .cooldown)
        #expect(front(-1, 0, nil) == .invalid)
        #expect(front(0.1, 0.1, nil) == .checkMedia)
        let blocked = PhantomStuck.window(dev: false, visible: true, page: true, dialog: true,
                                         process: true, gpu: true, reuse: true)
        #expect(blocked.skip == "the page's dialog")
    }

    @Test func ordinaryAndWorkerGroupsRequestOnlyNecessaryChecks() {
        var histories = 0
        var checks: [PhantomStuck.Memory] = []
        func policy(_ bytes: UInt64, worker: Bool, age: TimeInterval?, safe: Bool) -> PhantomStuck.Memory {
            PhantomStuck.memory(bytes: bytes, limit: 100, worker: worker, reloaded: {
                histories += 1
                return age
            }, allows: { request in
                checks.append(request)
                return safe
            })
        }
        #expect(policy(100, worker: true, age: nil, safe: true) == .keep)
        #expect(histories == 0 && checks.isEmpty)
        #expect(policy(101, worker: false, age: nil, safe: true) == .sleep)
        #expect(histories == 0 && checks == [.checkPages])
        #expect(policy(101, worker: true, age: 600, safe: true) == .reload)
        #expect(policy(200, worker: true, age: 1, safe: false) == .keep)
        #expect(policy(101, worker: true, age: 599, safe: true) == .stop)
        #expect(histories == 3 && checks == [.checkPages, .checkWorkers, .checkLoading, .checkLoading])
    }

    @Test func aTerminalCannotBeDiscardedByAnyWatchdogPath() {
        let browser = Browser(windowID: UUID())
        let shell = Tab(later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        defer {
            shell.close()
            for tab in browser.everyTab { tab.close() }
            if let id = browser.windowID {
                try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString).json"))
            }
        }
        shell.restore(url: TerminalPage.url, title: "Terminal")
        #expect(!browser.mayPutDown(shell))
        #expect(!browser.mayLighten(shell))
        #expect(!browser.mayReloadForMemory(shell))
        #expect(shell.builtPage == nil)
    }
}
#endif
