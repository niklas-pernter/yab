import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomTests {
    @Test func liveSwitchKeepsUnreadyAndPrivatePagesOffStage() async throws {
        let site = try LocalNetworkFixture()
        defer { site.stop() }
        site.route("/ready", .init("<!doctype html><title>ready</title><p>ready</p>"))
        let url = try #require(URL(string: site.root + "/ready"))
        let rect = NSRect(x: 0, y: 0, width: 640, height: 480)
        let stage = StageView(frame: rect)
        stage.wantsLayer = true
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = stage
        func make(_ shy: Bool = false) -> Tab {
            let config = Web.configuration(shy: shy, store: .nonPersistent(), extensions: false)
            return Tab(shy: shy, configuration: config, factory: .webKitOnly)
        }
        let left = make(), next = make(), secret = make(true)
        defer {
            stage.show(nil)
            for tab in [left, next, secret] { tab.close() }
            window.close()
        }
        let old = requireNativeWebKitFixture(left, "PhantomTests")
        stage.show(old, of: left.id, tab: left)
        StageView.beginLiveSwitch(from: left, to: next)
        #expect(stage.shows == left.id)
        for tab in [next, secret] {
            let web = requireNativeWebKitFixture(tab, "PhantomTests")
            tab.go(to: url)
            let loaded = try await Loaded.until(15) {
                !web.isLoading && web.url == url && web.backForwardList.currentItem != nil && web.title == "ready"
            }
            try #require(loaded)
        }
        StageView.beginLiveSwitch(from: left, to: secret)
        #expect(stage.shows == left.id)
        next.flagged = Flagged(host: try #require(url.host()), url: url)
        StageView.beginLiveSwitch(from: left, to: next)
        #expect(stage.shows == left.id)
        next.flagged = nil
        StageView.beginLiveSwitch(from: left, to: next)
        #expect(stage.shows == next.id)
        #expect(next.builtPage?.superview === stage)
        #expect(old.superview === stage)
        #expect(secret.builtPage?.superview == nil)
    }

    @Test func webKitFeaturesAreIndexedWithoutSharingValues() {
        let first = WKPreferences()
        let second = WKPreferences()
        let key = "MockCaptureDevicesEnabled"
        #expect(WebFeature.set(key, true, in: first))
        #expect(WebFeature.set(key, false, in: second))
        #expect(WebFeature.isOn(key, in: first) == true)
        #expect(WebFeature.isOn(key, in: second) == false)
        #expect(!WebFeature.set("YabMissingFeature", true, in: first))
        #expect(WebFeature.isOn("YabMissingFeature", in: first) == nil)
    }

    @Test func detachedTabsKeepTheExistingExceptions() {
        #expect(Web.inactivePolicy(slow: true, saving: false) == .throttle)
        #expect(Web.inactivePolicy(slow: false, saving: false) == .none)
        #expect(Web.inactivePolicy(slow: true, saving: true) == .suspend)
        #expect(Web.inactivePolicy(slow: false, saving: true) == .suspend)
    }

    #if PHANTOM_RUST
    @Test func aNewSessionWakesAParkedClock() throws {
        final class Session: NSObject {}
        let monitor = TerminalMonitor<Session>(delay: { _, _ in 4 }) { _ in }
        let first = Session()
        monitor.insert(first)
        let timer = try #require(monitor.timer)
        defer { timer.invalidate() }
        withExtendedLifetime(first) { timer.fire() }
        #expect(timer.fireDate.timeIntervalSinceNow > 2)
        monitor.insert(Session())
        #expect(monitor.timer === timer)
        #expect(timer.fireDate.timeIntervalSinceNow <= 1)
    }
    #endif

    @Test func oneClockForAllOpenShellsAndNoneAfterClosing() throws {
        final class Session: NSObject { var polls = 0 }
        let monitor = TerminalMonitor<Session> { $0.polls += 1 }
        var sessions = (0..<24).map { _ in Session() }
        // NSHashTable can keep autoreleased references through the run-loop
        // turn that adds an object. Let that turn finish before closing tabs.
        autoreleasepool { monitor.insert(sessions[0]) }
        let timer = try #require(monitor.timer)
        autoreleasepool { sessions.forEach(monitor.insert) }
        #expect(monitor.timer === timer)
        autoreleasepool { timer.fire() }
        #expect(sessions.allSatisfy { $0.polls == 1 })
        let released = { [weak closed = sessions[0]] in closed == nil }
        sessions.removeFirst()
        #expect(released())
        autoreleasepool { timer.fire() }
        #expect(sessions.allSatisfy { $0.polls == 2 })
        sessions.removeAll()
        timer.fire()
        #expect(!timer.isValid && monitor.timer == nil)
        let reopened = Session()
        monitor.insert(reopened)
        let next = try #require(monitor.timer)
        next.fire()
        #expect(next.isValid && reopened.polls == 1)
        next.invalidate()
    }

    @Test func aBusyAgentDoesNotRescanItsParentDirectory() {
        #expect(TerminalSession.needsFolder(previous: 0, current: 0))
        #expect(TerminalSession.needsFolder(previous: 0, current: 42))
        #expect(!TerminalSession.needsFolder(previous: 42, current: 42))
        #expect(TerminalSession.needsFolder(previous: 42, current: 43))
        #expect(TerminalSession.needsFolder(previous: 42, current: 0))
    }

    @Test func pendingAppearanceRunsOnceAlongsideNavigation() async {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let rect = NSRect(x: 0, y: 0, width: 400, height: 300)
        let page = PageView(frame: rect, configuration: config)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        var calls: [String] = []
        page.onWindow = { calls.append("navigation") }
        page.pendingTone = { calls.append("appearance") }
        window.contentView?.addSubview(page)
        #expect(page.pendingTone == nil)
        page.removeFromSuperview()
        window.contentView?.addSubview(page)
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
        #expect(calls == ["navigation", "appearance"])
    }
}
