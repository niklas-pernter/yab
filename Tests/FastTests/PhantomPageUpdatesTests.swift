#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomPageUpdatesTests {
    private final class CoveredWindow: NSWindow {
        var shown = false
        override var occlusionState: NSWindow.OcclusionState { shown ? .visible : [] }
    }

    @Test func coveredWindowsResumeOneAppearanceReadWhenVisible() {
        let rect = NSRect(x: 0, y: 0, width: 240, height: 160)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let page = PageView(frame: rect, configuration: config)
        let window = CoveredWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = page
        defer { window.close() }
        var reads = 0
        page.pendingTone = { reads += 1 }
        page.waitForToneVisibility()
        page.waitForToneVisibility()
        let changed = NSWindow.didChangeOcclusionStateNotification
        NotificationCenter.default.post(name: changed, object: window)
        #expect(reads == 0)
        window.shown = true
        NotificationCenter.default.post(name: changed, object: window)
        NotificationCenter.default.post(name: changed, object: window)
        #expect(reads == 1 && page.pendingTone == nil)
    }

    @Test func hidingThePageDropsItsSamplesAndKeepsAnOutstandingPreview() async throws {
        let rect = NSRect(x: 0, y: 0, width: 240, height: 160)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let page = PageView(frame: rect, configuration: config)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = page
        defer { page.stopLoading(); window.close() }
        page.loadHTMLString("<body>local</body>", baseURL: nil)
        for _ in 0..<150 where page.isLoading { try await Task.sleep(for: .milliseconds(20)) }
        try #require(!page.isLoading)
        let ticket = page.pageSamples.preview()
        var replies: [String] = []
        page.sampleToolbar(PageShot(width: 16, afterUpdates: false), color: true) { _, _ in replies.append("old") }
        page.pageSamples.reset(hidden: true)
        page.sampleToolbar(PageShot(width: 16, afterUpdates: false), color: false) { _, _ in replies.append("fresh") }
        try await Task.sleep(for: .milliseconds(50))
        #expect(replies.isEmpty)
        page.pageSamples.finishedPreview(page, ticket: ticket)
        for _ in 0..<150 where replies.isEmpty { try await Task.sleep(for: .milliseconds(20)) }
        #expect(replies == ["fresh"])
    }

    @Test func previewReleasesOnlyTheLatestToolbarSamples() async throws {
        let rect = NSRect(x: 0, y: 0, width: 240, height: 160)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let page = PageView(frame: rect, configuration: config)
        let window = NSWindow(contentRect: rect, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = page
        defer { page.stopLoading(); window.close() }
        page.loadHTMLString("<html><body>local</body></html>", baseURL: nil)
        for _ in 0..<150 where page.isLoading { try await Task.sleep(for: .milliseconds(20)) }
        try #require(!page.isLoading)
        var received: [Int] = []
        let samples = page.pageSamples
        let old = samples.preview()
        page.sampleToolbar(PageShot(width: 16, afterUpdates: false), color: false) { _, _ in received.append(0) }
        samples.reset()
        let active = samples.preview()
        for i in 1...3 {
            page.sampleToolbar(PageShot(width: 16, afterUpdates: false), color: false) { _, _ in received.append(i) }
        }
        page.sampleToolbar(PageShot(width: 64, afterUpdates: false), color: true) { _, _ in received.append(4) }
        samples.finishedPreview(page, ticket: old)
        #expect(received.isEmpty)
        samples.finishedPreview(page, ticket: active)
        for _ in 0..<150 where received.count < 2 { try await Task.sleep(for: .milliseconds(20)) }
        #expect(received == [3, 4])
    }

    @Test func latestURLAndColorConfirmationHaveIndependentDeadlines() {
        var clock = PhantomPageUpdates()
        let first = clock.update(.webKit, at: 2)
        let next = clock.update(.webKit, at: 2.1)
        #expect(next.deadline > first.deadline)
        let check = clock.update(.confirm, at: 2.2)
        #expect(check.deadline < next.deadline)
        let superseded = clock.update(.supersede, at: 2.25)
        #expect(superseded.deadline == next.deadline)
        let early = clock.update(.wake, at: first.deadline)
        #expect(!early.arrival && !early.confirm && !early.scroll)
        let due = clock.update(.wake, at: next.deadline)
        #expect(due.arrival && !due.confirm && !due.scroll)
        let late = clock.update(.wake, at: 6)
        #expect(late.arrival && late.deadline.isInfinite)
    }

    @Test func scrollingChangesOnlyLightnessAndCanShareAnArrival() {
        var clock = PhantomPageUpdates()
        let scroll = clock.update(.scroll, at: 10)
        let burst = clock.update(.scroll, at: 10.08)
        #expect(scroll.deadline == burst.deadline)
        let read = clock.update(.wake, at: scroll.deadline)
        #expect(read.scroll && !read.confirm && !read.arrival)
        _ = clock.update(.webKit, at: 13)
        _ = clock.update(.scroll, at: 13.25)
        let joined = clock.update(.wake, at: 13.41)
        #expect(joined.arrival && joined.scroll && !joined.confirm)
    }

    @Test func sampledColorsKeepTheFirstMajorityAndRejectMalformedStrips() throws {
        let pixels: [UInt8] = (0..<48).flatMap { i -> [UInt8] in
            let value: UInt8 = i < 12 ? 30 : i < 36 ? 40 : 80
            return [value, value, value, 255]
        }
        let color = try #require(PhantomPageUpdates.tone(pixels, width: 48, height: 1))
        let expected = (12.0 * 30.0 + 24.0 * 40.0) / 36.0 / 255.0
        #expect(abs(color.redComponent - expected) < 0.00001)
        #expect(PhantomPageUpdates.tone(pixels, width: 48, height: 2) == nil)
        #expect(PhantomPageUpdates.lightness([255, 255, 255, 255, 0, 0, 0, 0]) == 1)
        #expect(PhantomPageUpdates.lightness([64, 64, 64, 64]) == nil)
    }
}
#endif
