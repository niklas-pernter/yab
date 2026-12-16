#if PHANTOM_RUST
import AppKit
import PhantomTabs
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomFrameWorkTests {
    @Test func aDetachedPageStillReportsItsViewportAndScroll() {
        _ = NSApplication.shared
        let frame = NSRect(x: 0, y: 0, width: 320, height: 200)
        let window = NSWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let stage = NSView(frame: frame)
        window.contentView = stage
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        let page = PageView(frame: frame, configuration: configuration)
        defer { Tab.end(page); window.close() }
        stage.addSubview(page)
        page.scrollTop = 120
        let key = PageStills.key(page, on: stage)
        #expect(key.matchesCapture(page))
        var changed = key
        changed.dark.toggle()
        #expect(!changed.matchesCapture(page))
        changed = key
        changed.scale += 1
        #expect(!changed.matchesCapture(page))

        page.removeFromSuperview()
        changed.dark.toggle()
        #expect(changed.matchesCapture(page))
        changed = key
        changed.zoom += 0.1
        #expect(!changed.matchesCapture(page))
        changed = key
        changed.magnification += 0.1
        #expect(!changed.matchesCapture(page))
        page.scrollTop += 1
        #expect(key.matchesCapture(page))
        page.scrollTop += 1
        #expect(!key.matchesCapture(page))
    }

    private final class HeldSnapshot: WKWebView {
        var reply: (@MainActor @Sendable (NSImage?, Error?) -> Void)?

        override func takeSnapshot(with snapshotConfiguration: WKSnapshotConfiguration?,
                                   completionHandler: @escaping @MainActor @Sendable (NSImage?, Error?) -> Void) {
            reply = completionHandler
        }

        func deliver(_ image: NSImage) throws {
            let answer = try #require(reply)
            reply = nil
            answer(image, nil)
        }
    }

    @Test func aResizeRetiresTheCaptureBeforeAskingOnReplyAndAfterConversion() async throws {
        _ = NSApplication.shared
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        let web = HeldSnapshot(frame: NSRect(x: 0, y: 0, width: 96, height: 64), configuration: configuration)
        let cache = PageStills.shared, owner = UUID(), other = UUID()
        let enabled = PageStills.on
        PageStills.on = true
        defer { cache.forget(owner); cache.forget(other); PageStills.on = enabled; Tab.end(web) }
        let image = NSImage(size: web.bounds.size)
        image.addRepresentation(try #require(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 96, pixelsHigh: 64,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0)))
        func reserve(_ id: UUID) {
            var key = PageStills.key(web, on: web)
            key.y = 120 // Only PageView can report a live scroll offset.
            cache.take(web, owner: id, key: key, shy: true, deferred: true)
        }
        func nextTurn() async {
            await withCheckedContinuation { done in DispatchQueue.main.async { done.resume() } }
        }

        reserve(owner)
        web.setFrameSize(NSSize(width: 88, height: 64))
        await nextTurn()
        #expect(web.reply == nil)

        // A rejected request must release its ticket for an immediate retry.
        reserve(owner)
        await nextTurn()
        web.setFrameSize(NSSize(width: 80, height: 64))
        try web.deliver(image)
        reserve(owner)
        await nextTurn()
        try web.deliver(image)
        web.setFrameSize(NSSize(width: 72, height: 64))

        // The next valid conversion runs behind the stale one on the same queue.
        reserve(other)
        await nextTurn()
        try web.deliver(image)
        let stored = try await Loaded.until(5) { cache.kept(other) != nil }
        #expect(stored)
        #expect(cache.kept(owner) == nil)
    }

    @Test func latestWindowWinsAndThumbnailReadsShareItsTurn() {
        let cache = PhantomFrameCache()
        #expect(cache.queue(1))
        #expect(!cache.queue(0))
        #expect(!cache.queue(2))
        #expect(!cache.queue(1))
        #expect(Array(cache.drain(windows: 2)) == [1, 2, 0])
        #expect(cache.queue(2))
        #expect(Array(cache.drain(windows: 1)) == [2])
    }

    @Test func reopenedAndReplacedFramesCannotReleaseANewerSurface() {
        let cache = PhantomFrameCache()
        let id = UUID()
        let first = cache.store(id, bytes: 1, drawn: 0, reduced: false)
        #expect(cache.hidden(first, reading: false, now: 1) == 0.25)
        let second = cache.store(id, bytes: 1, drawn: 1.125, reduced: false)
        #expect(cache.hidden(second, reading: false, now: 1.125) == 0)
        let pending = cache.wake(now: 1.25)
        #expect(!pending.firm && pending.wait == 0.125)
        cache.busy(second, showing: true, reading: false)
        #expect(!cache.wake(now: 1.375).firm)
        #expect(cache.hidden(second, reading: false, now: 2) == 0.25)
        #expect(cache.wake(now: 2.25).firm)
    }

    @Test func manyHiddenSurfacesShareOneCacheWidePass() {
        let cache = PhantomFrameCache()
        for i in 0..<30 {
            let token = cache.store(UUID(), bytes: 1, drawn: 0, reduced: true)
            let wait = cache.hidden(token, reading: false, now: Double(i) / 1000)
            #expect(wait == (i == 0 ? 0.25 : 0))
        }
        let next = cache.wake(now: 0.25)
        #expect(next.firm && next.wait == 0)
        #expect(!cache.wake(now: 0.5).firm)
    }
}
#endif
