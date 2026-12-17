import AppKit
import CoreVideo
import CoreImage
import IOSurface
import WebKit
#if PHANTOM_RUST
import PhantomTabs
#endif

/// The last frame of each page that was on screen, kept so that going back
/// to its tab shows that page at once, in the frame the switch is drawn in,
/// whatever WebKit is doing (docs/page-snapshots.md).
///
/// A page coming back into the window has nothing to show until its web
/// content process has painted it again: a frame or two when it is idle,
/// a second or more when its scripts are busy. Until then the stage kept
/// the page just left in its place, another tab's page. Now it shows this
/// page's own last frame (a still), and the live page takes its place on
/// the first frame WebKit has drawn, as the system browser and Arc do.
///
/// A still is pictured by the page's own process (`takeSnapshot`) when the
/// page leaves the stage and when it settles while on it, drawn off the
/// main thread into an IOSurface that the render server shows without a
/// copy, and kept in this app's memory only: private tabs' stills never
/// reach the disk, nobody's do. It is used only while everything it was
/// drawn for still holds (`Key`): the same address, size, scale, zoom,
/// appearance and scroll. Anything else and the page comes in as before.
@MainActor
final class PageStills {
    static let shared = PageStills()

    /// Off only for measuring what stills change (`stills` bench verb, or
    /// the `stills` setting "off" in a test world).
    static var on = !(Store.testing && Store.settings.string(forKey: "stills") == "off") && !LinkGap.cut("stills")

    /// What a still was drawn for. Shown only for exactly this.
    struct Key: Equatable {
        var url: URL?
        /// Points, the stage's: the page is shown at its stage's size.
        var size: CGSize
        var scale: CGFloat
        var zoom: CGFloat
        var magnification: CGFloat
        var dark: Bool
        /// Where the page was scrolled to, as it last said (`PageView.scrollTop`).
        var y: Double

        /// Why a still drawn for `self` can't stand in for a page now at
        /// `now`, or nil when it can.
        func refusal(for now: Key) -> String? {
            #if PHANTOM_RUST
            return frameRefusal(for: now, loose: false)
            #else
            if url != now.url { return "address" }
            if abs(size.width - now.size.width) > 0.5 || abs(size.height - now.size.height) > 0.5 { return "size" }
            if scale != now.scale { return "scale" }
            if abs(zoom - now.zoom) > 0.001 || abs(magnification - now.magnification) > 0.001 { return "zoom" }
            if dark != now.dark { return "appearance" }
            if abs(y - now.y) > 1 { return "scroll" }
            return nil
            #endif
        }

        #if PHANTOM_RUST
        /// A switch can detach the page before WebKit is asked or answers.
        /// Its bounds still describe the picture, but the stage's scale and
        /// appearance are known only while the page is in a window.
        @MainActor func matchesCapture(_ web: WKWebView) -> Bool {
            var now = PageStills.key(web, on: web.superview ?? web)
            now.size = web.bounds.size
            if web.window == nil {
                now.scale = scale
                now.dark = dark
            }
            if !(web is PageView) { now.y = y }
            return refusal(for: now) == nil
        }
        #endif

        /// The same for a page being built again in its place (a closed tab
        /// brought back): it has no address nor scroll of its own yet, so
        /// only where and how it is shown count.
        func looseRefusal(for now: Key) -> String? {
            #if PHANTOM_RUST
            return frameRefusal(for: now, loose: true)
            #else
            if abs(size.width - now.size.width) > 0.5 || abs(size.height - now.size.height) > 0.5 { return "size" }
            if scale != now.scale { return "scale" }
            if dark != now.dark { return "appearance" }
            return nil
            #endif
        }
    }

    @MainActor
    final class Still {
        fileprivate(set) var owner: UUID
        #if PHANTOM_RUST
        fileprivate var token: UInt64 = 0
        fileprivate var readers = 0
        #endif
        let key: Key
        fileprivate(set) var surface: IOSurface
        /// Drawn at half the page's pixels: a still not looked at lately.
        fileprivate(set) var reduced: Bool
        let shy: Bool
        /// When it was drawn or last shown, for which goes first.
        fileprivate(set) var used: CFTimeInterval
        /// On a stage now: never made volatile, never dropped from under it.
        fileprivate(set) var showing = 0
        /// When the page was pictured.
        let drawn = CACurrentMediaTime()
        /// Being halved off the main thread: its surface is read there.
        fileprivate var halving = false

        fileprivate init(owner: UUID, key: Key, surface: IOSurface, reduced: Bool, shy: Bool) {
            self.owner = owner
            self.key = key
            self.surface = surface
            self.reduced = reduced
            self.shy = shy
            used = CACurrentMediaTime()
        }

        var bytes: Int { surface.allocationSize }
        var pixels: CGSize { CGSize(width: surface.width, height: surface.height) }
    }

    private var stills: [UUID: Still] = [:]
    #if PHANTOM_RUST
    private let frames = PhantomFrameCache()
    private typealias Capture = UInt64
    private struct PendingWindow { weak var browser: Browser? }
    private var pendingWindows: [UInt: PendingWindow] = [:]
    #else
    /// Owners whose still stands for a page built again in its place
    /// (`rehome(loose:)`), matched by `Key.looseRefusal`.
    private var loose: Set<UUID> = []
    /// Keep one request token per pending image through the background
    /// conversion. A late callback cannot remove a newer request, and a
    /// closed tab leaves no permanent entry in the cache.
    private final class Capture: Sendable {
        let start: CFTimeInterval
        init(_ start: CFTimeInterval) { self.start = start }
    }
    private var asked: [UUID: Capture] = [:]
    #endif
    /// The tabs a switch is likely to go to next: the space on screen and
    /// the pages in front of the spaces beside it (`near`). Theirs are kept
    /// whole; everyone else's are halved.
    private var near: Set<UUID> = []
    private var pressure: DispatchSourceMemoryPressure?
    private var appearance: NSObjectProtocol?
    private let queue = DispatchQueue(label: "page stills", qos: .userInitiated)

    /// How many bytes of stills are kept at most: a share of the Mac's
    /// memory, between 48 and 256 MB. A whole still of a page on a Retina
    /// screen is 16 to 30 MB; a halved one a quarter of that.
    static let budget: Int = {
        if Store.testing, let mb = Store.settings.object(forKey: "stills.mb") as? Int, mb > 0 { return mb << 20 }
        return budget(memory: ProcessInfo.processInfo.physicalMemory)
    }()

    nonisolated static func budget(memory: UInt64) -> Int {
        Int(min(256 << 20, max(48 << 20, memory / 96)))
    }

    /// How many of the most recently used are kept whole whatever space
    /// they are in: going back and forth between two or three tabs.
    static let whole = 3

    // MARK: - what the bench reads

    private(set) var hits = 0
    private(set) var misses: [String: Int] = [:]
    private(set) var captures = 0
    private(set) var failed = 0
    /// Chromium stills made from the page's last whole picture, not asked for.
    private(set) var reused = 0
    private(set) var captureMs: [Double] = []
    /// The main thread's own share of each picture: asking, and taking the
    /// answer (WebKit's own handling of its reply comes before it).
    private(set) var mainMs: [Double] = []

    var report: [String: Any] {
        [
            "on": PageStills.on,
            "count": stills.count,
            "bytes": stills.values.reduce(0) { $0 + $1.bytes },
            "budget": PageStills.budget,
            "reduced": stills.values.filter(\.reduced).count,
            "hits": hits, "misses": misses, "captures": captures, "failed": failed, "reused": reused,
            "capture_ms": captureMs.suffix(40).map { ($0 * 10).rounded() / 10 },
            "main_ms": mainMs.suffix(80).map { ($0 * 100).rounded() / 100 },
            "near": near.count,
            "owners": stills.values.sorted { $0.used > $1.used }.map {
                ["id": String($0.owner.uuidString.prefix(8)).lowercased(), "mb": Double($0.bytes) / 1_048_576,
                 "reduced": $0.reduced, "w": $0.pixels.width, "h": $0.pixels.height, "showing": $0.showing]
            },
        ]
    }

    func resetCounts() {
        hits = 0
        misses = [:]
        captures = 0
        failed = 0
        reused = 0
        captureMs = []
        mainMs = []
    }

    private init() {
        let source = DispatchSource.makeMemoryPressureSource(eventMask: [.warning, .critical], queue: .main)
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                guard let self, let event = self.pressure?.data else { return }
                self.relieve(critical: event.contains(.critical))
            }
        }
        source.resume()
        pressure = source
        // Fonts and sizes of Settings › Appearance lay every page out anew.
        appearance = NotificationCenter.default.addObserver(forName: PageAppearance.changed, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.forgetAll() }
        }
    }

    // MARK: - asking for one

    /// The still of `owner`'s page if it was drawn for exactly `key`, made
    /// ready to show; nil, with the reason counted, otherwise.
    func still(for owner: UUID, matching key: Key) -> Still? {
        guard PageStills.on else { return nil }
        guard let still = stills[owner] else {
            misses["none", default: 0] += 1
            return nil
        }
        #if PHANTOM_RUST
        let reopened = frames.loose(still.token)
        #else
        let reopened = loose.contains(owner)
        #endif
        if let why = reopened ? still.key.looseRefusal(for: key) : still.key.refusal(for: key) {
            misses[why, default: 0] += 1
            drop(owner)
            return nil
        }
        // Kept volatile while unseen: the kernel may have taken it back.
        guard still.showing > 0 || ready(still) else {
            misses["purged", default: 0] += 1
            #if !PHANTOM_RUST
            drop(owner)
            #endif
            return nil
        }
        hits += 1
        still.used = CACurrentMediaTime()
        #if PHANTOM_RUST
        frames.touch(still.token)
        #endif
        return still
    }

    /// Whether `still(for:matching:)` would most likely give one, without
    /// counting or dropping anything.
    func has(_ owner: UUID, matching key: Key) -> Bool {
        guard PageStills.on, let still = stills[owner] else { return false }
        return still.key.refusal(for: key) == nil
    }

    /// On a stage, and off it again.
    func shown(_ still: Still) {
        still.showing += 1
        #if PHANTOM_RUST
        frames.busy(still.token, showing: true, reading: still.readers > 0)
        #endif
    }

    func hidden(_ still: Still) {
        still.showing = max(0, still.showing - 1)
        guard still.showing == 0 else { return }
        #if PHANTOM_RUST
        let delay = frames.hidden(still.token, reading: still.readers > 0, now: CACurrentMediaTime())
        if delay > 0 { wakeFrames(after: delay) }
        #else
        // A frame or two later: the render server may still be drawing it.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak self, weak still] in
            guard let self, let still, still.showing == 0, !still.halving, self.stills[still.owner] === still else { return }
            self.firm()
        }
        #endif
    }

    #if PHANTOM_RUST
    private func wakeFrames(after delay: Double) {
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
            guard let self else { return }
            let next = frames.wake(now: CACurrentMediaTime())
            if next.wait > 0 { wakeFrames(after: next.wait) }
            if next.firm { firm() }
        }
    }

    /// Resolve the final window after selection has settled. Multiple
    /// thumbnail replies share that window's fit pass on the next turn.
    fileprivate func scheduleFit(for browser: Browser? = nil) {
        let key = browser.map { UInt(bitPattern: ObjectIdentifier($0)) } ?? 0
        if let browser { pendingWindows[key] = PendingWindow(browser: browser) }
        guard frames.queue(key) else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            let work = frames.drain(windows: pendingWindows.count)
            var latest: Browser?
            for key in work {
                if let owner = pendingWindows[key]?.browser { latest = owner; break }
            }
            pendingWindows.removeAll(keepingCapacity: true)
            if let latest { keepNear(latest.stillsNear) }
            else if work.last == 0 { fit() }
        }
    }
    #endif

    // MARK: - drawing one

    /// Keep the same request through the WebKit reply and off-thread
    /// conversion. A timed-out picture cannot replace a newer one.
    private func begin(_ owner: UUID, key: Key, now: Double, reuse: Double) -> Capture? {
        #if PHANTOM_RUST
        let matches = stills[owner].map { $0.key.refusal(for: key) == nil } ?? false
        return frames.begin(owner, now: now, reuse: reuse, matches: matches)
        #else
        if let request = asked[owner], now - request.start < 4 { return nil }
        if let kept = stills[owner], kept.key.refusal(for: key) == nil, now - kept.drawn < reuse { return nil }
        let request = Capture(now)
        asked[owner] = request
        return request
        #endif
    }

    @discardableResult
    private func reply(_ owner: UUID, _ request: Capture, finish: Bool) -> Bool {
        #if PHANTOM_RUST
        return frames.reply(owner, request: request, finish: finish)
        #else
        guard asked[owner] === request else { return false }
        if finish { asked[owner] = nil }
        return true
        #endif
    }

    private func accepts(_ web: WKWebView?, owner: UUID, key: Key, request: Capture, finish: Bool = false) -> Bool {
        guard reply(owner, request, finish: finish) else { return false }
        #if PHANTOM_RUST
        guard Self.on, let web, key.matchesCapture(web) else {
            if !finish { reply(owner, request, finish: true) }
            return false
        }
        #endif
        return true
    }

    /// The page as it is now, pictured by its own process and kept for
    /// `owner`, for exactly `key`. One picture at a time a page; a page that
    /// doesn't answer within a few seconds is let be.
    func take(_ web: WKWebView, owner: UUID, key: Key, shy: Bool, deferred: Bool = false) {
        guard PageStills.on, key.size.width >= 32, key.size.height >= 32, key.scale > 0 else { return }
        let now = CACurrentMediaTime()
        guard let request = begin(owner, key: key, now: now, reuse: 2) else { return }
        #if PHANTOM_RUST
        if deferred {
            // Reserve before yielding. A close, navigation, transfer or
            // critical pressure can retire this request before WebKit starts.
            DispatchQueue.main.async { [weak self] in
                guard let self, self.accepts(web, owner: owner, key: key, request: request) else { return }
                self.capture(web, owner: owner, key: key, shy: shy, request: request, now: now)
            }
            return
        }
        #endif
        capture(web, owner: owner, key: key, shy: shy, request: request, now: now)
    }

    private func capture(_ web: WKWebView, owner: UUID, key: Key, shy: Bool, request: Capture, now: Double) {
        let configuration = WKSnapshotConfiguration()
        // What it shows now: a page leaving the window draws no more.
        configuration.afterScreenUpdates = false
        let asking = CACurrentMediaTime()
        #if PHANTOM_RUST
        let preview = (web as? PageView)?.pageSamples.preview()
        #endif
        web.takeSnapshot(with: configuration) { [weak self, weak web] image, _ in
            MainActor.assumeIsolated {
                #if PHANTOM_RUST
                defer {
                    if let page = web as? PageView, let preview {
                        page.pageSamples.finishedPreview(page, ticket: preview)
                    }
                }
                #endif
                guard let self else { return }
                let heard = CACurrentMediaTime()
                defer { self.mainMs.append((CACurrentMediaTime() - heard) * 1000) }
                guard self.accepts(web, owner: owner, key: key, request: request) else { return }
                // WebKit's own bitmap, never redrawn here (NSImage.cgImage
                // would draw it again on this thread).
                guard let image, let rep = image.representations.first,
                      let picture = rep.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
                    self.reply(owner, request, finish: true)
                    self.failed += 1
                    return
                }
                let pixels = CGSize(width: (key.size.width * key.scale).rounded(), height: (key.size.height * key.scale).rounded())
                self.queue.async { [weak web] in
                    let surface = PageStills.surface(from: picture, pixels: pixels)
                    DispatchQueue.main.async { [weak web] in
                        MainActor.assumeIsolated {
                            guard self.accepts(web, owner: owner, key: key, request: request, finish: true) else { return }
                            guard let surface else {
                                self.failed += 1
                                return
                            }
                            self.captures += 1
                            self.captureMs.append((CACurrentMediaTime() - now) * 1000)
                            if self.captureMs.count > 200 { self.captureMs.removeFirst(100) }
                            self.store(Still(owner: owner, key: key, surface: surface, reduced: false, shy: shy))
                        }
                    }
                }
            }
        }
        mainMs.append((CACurrentMediaTime() - asking) * 1000)
        if mainMs.count > 200 { mainMs.removeFirst(100) }
    }

    /// Chromium supplies its own pixels through the page seam. Cache them
    /// under the same viewport/scroll/appearance key as a WebKit still.
    func take(_ page: ChromiumPage, owner: UUID, key: Key, shy: Bool) {
        guard Self.on, key.size.width >= 32, key.size.height >= 32, key.scale > 0 else { return }
        let revision = page.navigationTab?.engineNavigationRevision
        func matches() -> Bool {
            page.navigationTab?.gone == false && page.navigationTab?.builtPage === page &&
                page.navigationTab?.engineNavigationRevision == revision && page.url == key.url && page.bounds.size == key.size && page.pageZoom == key.zoom &&
                page.magnification == key.magnification && abs((page.navigationTab?.lastY ?? 0) - key.y) <= 1
        }
        guard matches() else { return }
        let now = CACurrentMediaTime()
        guard let request = begin(owner, key: key, now: now, reuse: 30) else { return }
        let pixels = CGSize(width: (key.size.width * key.scale).rounded(), height: (key.size.height * key.scale).rounded())
        // The page was just pictured whole as it is now, for the tone's look
        // after the scroll that brought this still (ChromiumPage.RecentWhole):
        // that picture, rather than the window drawn and read back again.
        if let encoded = page.recentWholePicture() {
            let size = key.size, scale = key.scale
            queue.async {
                let picture = ChromiumPage.picture(encoded, page: size, rect: CGRect(origin: .zero, size: size), width: size.width, backing: scale)?
                    .cgImage(forProposedRect: nil, context: nil, hints: nil)
                let surface = picture.flatMap { Self.surface(from: $0, pixels: pixels) }
                DispatchQueue.main.async {
                    guard self.reply(owner, request, finish: true) else { return }
                    guard let surface, matches() else { self.failed += 1; return }
                    self.captures += 1
                    self.reused += 1
                    self.captureMs.append((CACurrentMediaTime() - now) * 1000)
                    if self.captureMs.count > 200 { self.captureMs.removeFirst(100) }
                    self.store(Still(owner: owner, key: key, surface: surface, reduced: false, shy: shy))
                }
            }
            return
        }
        // Asked now, ahead of the page's hide (the stage calls this before the
        // page leaves it): Chromium pictures a page only while it is shown.
        page.snapshotInOrder(PageShot(afterUpdates: false, brief: true)) { [weak self] image, _ in
            guard let self, self.reply(owner, request, finish: false) else { return }
            guard matches(), let picture = image?.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
                self.reply(owner, request, finish: true)
                self.failed += 1
                return
            }
            self.queue.async {
                let surface = Self.surface(from: picture, pixels: pixels)
                DispatchQueue.main.async {
                    guard self.reply(owner, request, finish: true) else { return }
                    guard let surface, matches() else { return }
                    self.captures += 1
                    self.captureMs.append((CACurrentMediaTime() - now) * 1000)
                    if self.captureMs.count > 200 { self.captureMs.removeFirst(100) }
                    self.store(Still(owner: owner, key: key, surface: surface, reduced: false, shy: shy))
                }
            }
        }
    }

    /// `owner`'s still kept under `to` instead: a page left for another, its
    /// last frame kept for its place in the tab's history (Tab.itemStills).
    /// Only a still of the page as it was last shown (`now`, its address
    /// aside): one drawn before a scroll it didn't catch up with is dropped.
    func move(_ owner: UUID, to: UUID, like now: Key) {
        guard PageStills.on, let still = stills[owner] else { return }
        var now = now
        now.url = still.key.url
        guard still.key.refusal(for: now) == nil else { return }
        transfer(still, to: to, loose: false)
    }

    /// A closed tab's last frame kept for ⇧⌘T, and given to the tab
    /// that brings it back (Browser.remember, Browser.reopen).
    func rehome(_ owner: UUID, to: UUID, loose: Bool = false) {
        guard PageStills.on, let still = stills[owner] else { return }
        transfer(still, to: to, loose: loose)
    }

    private func transfer(_ still: Still, to: UUID, loose: Bool) {
        #if PHANTOM_RUST
        // Preserve display and background reader counts across the move.
        // Two wrappers for one surface could disagree on purgeability.
        let now = CACurrentMediaTime()
        guard frames.move(still.token, to: to, now: now, loose: loose) else { return }
        stills[still.owner] = nil
        still.owner = to
        still.used = now
        stills[to] = still
        #else
        stills[still.owner] = nil
        self.loose.remove(still.owner)
        if loose { self.loose.insert(to) }
        stills[to] = Still(owner: to, key: still.key, surface: still.surface, reduced: still.reduced, shy: still.shy)
        #endif
        fit()
    }

    /// `owner`'s still as a picture of its own, its pixels copied out of
    /// the surface (which may be taken back once it is unseen), at the
    /// page's size in points.
    func picture(of owner: UUID) -> NSImage? {
        guard PageStills.on, let still = stills[owner], still.showing > 0 || ready(still) else { return nil }
        let image = CIImage(ioSurface: still.surface)
        guard let copy = CIContext(options: [.cacheIntermediates: false]).createCGImage(image, from: image.extent) else { return nil }
        return NSImage(cgImage: copy, size: still.key.size)
    }

    /// The same, small, drawn off the main thread: ⌃Tab asks for every tile
    /// at once, and a still of a whole 5K window takes tens of milliseconds.
    func picture(of owner: UUID, width: CGFloat, done: @escaping @MainActor (NSImage?) -> Void) {
        guard PageStills.on, let still = stills[owner], still.showing > 0 || ready(still) else { return done(nil) }
        let surface = still.surface, size = still.key.size
        #if PHANTOM_RUST
        still.readers += 1
        frames.busy(still.token, showing: still.showing > 0, reading: true)
        #endif
        DispatchQueue.global(qos: .userInitiated).async {
            let source = CIImage(ioSurface: surface)
            let scale = min(1, 2 * width / max(source.extent.width, 1))
            let image = source.transformed(by: CGAffineTransform(scaleX: scale, y: scale))
            let copy = CIContext(options: [.cacheIntermediates: false]).createCGImage(image, from: image.extent)
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    #if PHANTOM_RUST
                    still.readers -= 1
                    let current = self.stills[owner] === still
                    if still.readers == 0, self.stills[still.owner] === still {
                        self.frames.busy(still.token, showing: still.showing > 0, reading: false)
                        self.scheduleFit()
                    }
                    guard current else { return done(nil) }
                    #endif
                    done(copy.map { NSImage(cgImage: $0, size: size) })
                }
            }
        }
    }

    /// The still kept under `owner`, whatever page it is now asked for:
    /// the caller has matched it (a history entry's address and size).
    func kept(_ owner: UUID) -> Still? {
        guard PageStills.on, let still = stills[owner] else { return nil }
        guard still.showing > 0 || ready(still) else {
            #if !PHANTOM_RUST
            drop(owner)
            #endif
            return nil
        }
        still.used = CACurrentMediaTime()
        #if PHANTOM_RUST
        frames.touch(still.token)
        #endif
        return still
    }

    private func store(_ still: Still) {
        #if PHANTOM_RUST
        still.token = frames.store(still.owner, bytes: still.bytes, drawn: still.drawn, reduced: still.reduced)
        #else
        loose.remove(still.owner)
        #endif
        stills[still.owner] = still
        fit()
    }

    // MARK: - letting go

    /// The page went somewhere else, slept or closed: its still is no
    /// longer it, and a picture still on its way is not either.
    func forget(_ owner: UUID) {
        drop(owner, cancel: true)
    }

    func forgetAll() {
        #if PHANTOM_RUST
        frames.clear()
        #else
        asked.removeAll()
        loose.removeAll()
        #endif
        stills.removeAll()
    }

    private func drop(_ owner: UUID, cancel: Bool = false) {
        #if PHANTOM_RUST
        frames.remove(owner, cancel: cancel)
        #else
        if cancel { asked[owner] = nil }
        loose.remove(owner)
        #endif
        stills[owner] = nil
    }

    /// The tabs a switch is likely to go to next (`Browser.stillsNear`).
    func keepNear(_ owners: Set<UUID>) {
        #if PHANTOM_RUST
        if owners != near { frames.near(owners) }
        #endif
        near = owners
        fit()
    }

    /// Memory short: everything but the few most recent goes; out, all of it.
    func relieve(critical: Bool) {
        #if PHANTOM_RUST
        apply(critical ? PhantomFrameCritical : PhantomFrameWarning)
        #else
        if critical { asked.removeAll() }
        let order = stills.values.sorted { $0.used > $1.used }
        for (index, still) in order.enumerated() where still.showing == 0 && (critical || index >= 2) {
            stills[still.owner] = nil
        }
        fit()
        #endif
    }

    #if PHANTOM_RUST
    /// The Rust cache has already retired evictions and reserved reductions.
    /// Acknowledge only transitions macOS actually carried out.
    private func apply(_ mode: Int) {
        let changes = frames.changes(mode, count: stills.count, budget: Self.budget, whole: Self.whole, kept: Self.kept)
        for change in changes {
            let owner = UUID(uuid: change.owner.bytes)
            guard let still = stills[owner], still.token == change.token else { continue }
            switch Int(change.action) {
            case PhantomFrameDrop:
                stills[owner] = nil
            case PhantomFrameReduce:
                reduce(owner)
            case PhantomFrameHold:
                _ = ready(still)
            case PhantomFrameLoosen:
                if still.surface.setPurgeable(Self.volatile, oldState: nil) == KERN_SUCCESS {
                    frames.resident(still.token, held: false)
                }
            default:
                assertionFailure("Unknown preview action")
            }
        }
    }
    #endif

    /// Within the budget: the most recent and the near ones whole, the
    /// rest halved, the oldest dropped.
    private func fit() {
        #if PHANTOM_RUST
        apply(PhantomFrameFit)
        #else
        let plan = PageStills.plan(stills.values.map {
            Entry(owner: $0.owner, used: $0.used, bytes: $0.bytes, reduced: $0.reduced, near: near.contains($0.owner), showing: $0.showing > 0)
        }, budget: PageStills.budget, whole: PageStills.whole)
        for owner in plan.drop { stills[owner] = nil }
        for owner in plan.reduce { reduce(owner) }
        firm()
        #endif
    }

    /// The most recently used stills stay out of the kernel's reach, up to
    /// half the budget and at least two; only the older ones are volatile.
    /// Volatile memory is the first the kernel takes back whenever it needs
    /// pages, not only when memory is short: on adhd with every still
    /// volatile but two, a tab left four switches before had lost its still
    /// in half the takes. Our own memory pressure source drops the whole
    /// ones when memory really is short (`relieve`).
    static let kept = 2

    /// The most recent made whole within half the budget, every other still
    /// not on a stage volatile; one the kernel took back meanwhile goes.
    private func firm() {
        #if PHANTOM_RUST
        apply(PhantomFrameFirm)
        #else
        var held = 0
        for (index, still) in stills.values.sorted(by: { $0.used > $1.used }).enumerated()
            where still.showing == 0 && !still.halving {
            if index < PageStills.kept || held + still.bytes <= PageStills.budget / 2 {
                held += still.bytes
                if !keep(still.surface) { stills[still.owner] = nil }
            } else {
                loosen(still.surface)
            }
        }
        #endif
    }

    struct Entry: Equatable {
        var owner: UUID
        var used: CFTimeInterval
        var bytes: Int
        var reduced: Bool
        var near: Bool
        var showing: Bool
    }

    /// Which stills to halve and which to drop: the `whole` most recent,
    /// the near ones and any on a stage stay as they are; the others are
    /// halved (a quarter of the bytes); then, oldest first, stills go until
    /// what is left is within the budget. On a stage is never dropped.
    nonisolated static func plan(_ entries: [Entry], budget: Int, whole: Int) -> (reduce: [UUID], drop: [UUID]) {
        #if PHANTOM_RUST
        return PhantomTabPolicy.previews(entries, budget: budget, whole: whole)
        #else
        return swiftPlan(entries, budget: budget, whole: whole)
        #endif
    }

    nonisolated static func swiftPlan(_ entries: [Entry], budget: Int, whole: Int) -> (reduce: [UUID], drop: [UUID]) {
        let order = entries.sorted { $0.used > $1.used }
        var reduce: [UUID] = []
        var sizes: [UUID: Int] = [:]
        for (index, entry) in order.enumerated() {
            let keepWhole = index < whole || entry.near || entry.showing
            if !keepWhole, !entry.reduced {
                reduce.append(entry.owner)
                sizes[entry.owner] = entry.bytes / 4
            } else {
                sizes[entry.owner] = entry.bytes
            }
        }
        var total = sizes.values.reduce(0, +)
        var drop: [UUID] = []
        for entry in order.reversed() where total > budget && !entry.showing {
            drop.append(entry.owner)
            total -= sizes[entry.owner] ?? 0
        }
        return (reduce.filter { !drop.contains($0) }, drop)
    }

    private func reduce(_ owner: UUID) {
        guard let still = stills[owner], !still.reduced, still.showing == 0 else { return }
        #if PHANTOM_RUST
        guard ready(still) else { return }
        #else
        // Marked now, so a second fit doesn't halve it again while this runs.
        still.reduced = true
        guard keep(still.surface) else {
            stills[owner] = nil
            return
        }
        #endif
        let source = still.surface
        still.halving = true
        let pixels = CGSize(width: max(1, (still.pixels.width / 2).rounded()), height: max(1, (still.pixels.height / 2).rounded()))
        queue.async {
            let half = PageStills.halve(source, to: pixels)
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    still.halving = false
                    #if PHANTOM_RUST
                    guard self.stills[still.owner] === still else { return }
                    let accepted = self.frames.reduced(still.token, bytes: half?.allocationSize ?? 0)
                    guard accepted, let half else {
                        self.firm()
                        return
                    }
                    still.reduced = true
                    still.surface = half
                    // The aligned allocation can exceed a quarter of the
                    // source. Recheck the budget with the actual byte count.
                    self.fit()
                    #else
                    guard let half, self.stills[owner] === still, still.showing == 0 else {
                        // Shown meanwhile, or not halved: still whole.
                        still.reduced = false
                        if self.stills[owner] === still, still.showing == 0 { self.loosen(source) }
                        return
                    }
                    still.surface = half
                    self.firm()
                    #endif
                }
            }
        }
    }

    // MARK: - surfaces

    /// kIOSurfacePurgeable…: Swift names their cases differently from one
    /// SDK to the next.
    nonisolated static let nonVolatile = IOSurfacePurgeabilityState(rawValue: 0)
    nonisolated static let volatile = IOSurfacePurgeabilityState(rawValue: 1)
    nonisolated static let empty = IOSurfacePurgeabilityState(rawValue: 2)

    /// Always check the kernel when about to read a surface. A purged
    /// image cannot become a cache hit on a later attempt.
    private func ready(_ still: Still) -> Bool {
        #if PHANTOM_RUST
        var old = Self.nonVolatile
        guard still.surface.setPurgeable(Self.nonVolatile, oldState: &old) == KERN_SUCCESS, old != Self.empty else {
            drop(still.owner)
            return false
        }
        frames.resident(still.token, held: true)
        return true
        #else
        return keep(still.surface)
        #endif
    }

    #if !PHANTOM_RUST
    /// Volatile while unseen: the kernel may take it back under pressure
    /// rather than squeeze pages for it, and it doesn't count against the
    /// app's footprint meanwhile.
    private func loosen(_ surface: IOSurface) {
        _ = surface.setPurgeable(PageStills.volatile, oldState: nil)
    }

    /// Made whole again for showing; false when the kernel had taken it.
    private func keep(_ surface: IOSurface) -> Bool {
        var old = PageStills.nonVolatile
        _ = surface.setPurgeable(PageStills.nonVolatile, oldState: &old)
        return old != PageStills.empty
    }
    #endif

    nonisolated private static func make(_ pixels: CGSize) -> IOSurface? {
        let width = Int(pixels.width), height = Int(pixels.height)
        guard width > 0, height > 0 else { return nil }
        let row = IOSurfaceAlignProperty(kIOSurfaceBytesPerRow, width * 4)
        return IOSurface(properties: [
            .width: width, .height: height, .bytesPerElement: 4, .bytesPerRow: row,
            .allocSize: row * height, .pixelFormat: kCVPixelFormatType_32BGRA,
        ])
    }

    /// The color space the screen shows a page in. WebKit hands back its
    /// pictures in extended range, half floats; drawn into 8 bits here.
    nonisolated private static func space(of picture: CGImage) -> CGColorSpace {
        if let space = picture.colorSpace, space.model == .rgb, !CGColorSpaceUsesExtendedRange(space),
           space.name != CGColorSpace.linearSRGB, space.name != CGColorSpace.extendedLinearSRGB {
            return space
        }
        return CGColorSpace(name: CGColorSpace.displayP3) ?? CGColorSpaceCreateDeviceRGB()
    }

    nonisolated static func surface(from picture: CGImage, pixels: CGSize) -> IOSurface? {
        // What WebKit drew, at the size asked for; scaled to fit if it
        // drew at another scale.
        guard let surface = make(pixels) else { return nil }
        let space = space(of: picture)
        draw(into: surface, space: space) { context, rect in
            context.interpolationQuality = .medium
            context.draw(picture, in: rect)
        }
        return surface
    }

    nonisolated static func halve(_ source: IOSurface, to pixels: CGSize) -> IOSurface? {
        guard let surface = make(pixels) else { return nil }
        _ = source.lock(options: .readOnly, seed: nil)
        defer { _ = source.unlock(options: .readOnly, seed: nil) }
        let space = surfaceSpace(source)
        guard let provider = CGDataProvider(dataInfo: nil, data: source.baseAddress,
                                            size: source.bytesPerRow * source.height, releaseData: { _, _, _ in }),
              let image = CGImage(width: source.width, height: source.height, bitsPerComponent: 8, bitsPerPixel: 32,
                                  bytesPerRow: source.bytesPerRow, space: space,
                                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue),
                                  provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return nil }
        draw(into: surface, space: space) { context, rect in
            context.interpolationQuality = .medium
            context.draw(image, in: rect)
        }
        return surface
    }

    nonisolated private static let spaceKey = "IOSurfaceColorSpace" as CFString

    nonisolated private static func surfaceSpace(_ surface: IOSurface) -> CGColorSpace {
        if let list = IOSurfaceCopyValue(surface, spaceKey), let space = CGColorSpace(propertyListPlist: list as CFPropertyList) { return space }
        return CGColorSpace(name: CGColorSpace.displayP3) ?? CGColorSpaceCreateDeviceRGB()
    }

    nonisolated private static func draw(into surface: IOSurface, space: CGColorSpace, _ body: (CGContext, CGRect) -> Void) {
        _ = surface.lock(options: [], seed: nil)
        defer { _ = surface.unlock(options: [], seed: nil) }
        guard let context = CGContext(
            data: surface.baseAddress, width: surface.width, height: surface.height, bitsPerComponent: 8,
            bytesPerRow: surface.bytesPerRow, space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        ) else { return }
        let rect = CGRect(x: 0, y: 0, width: surface.width, height: surface.height)
        // Opaque under the page: a page with no ground of its own is white.
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(rect)
        body(context, rect)
        // Tagged, so the render server shows it in the colors it was drawn in.
        if let list = space.copyPropertyList() { IOSurfaceSetValue(surface, spaceKey, list) }
    }
}

extension PageStills {
    /// What a page on `stage` would be shown for now, from the page's own
    /// state and the stage it is (or will be) on.
    static func key(_ page: ChromiumPage, on stage: NSView) -> Key {
        Key(url: page.url, size: stage.bounds.size, scale: stage.window?.backingScaleFactor ?? 2,
            zoom: page.pageZoom, magnification: page.magnification,
            dark: stage.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua,
            y: page.navigationTab?.lastY ?? 0)
    }

    static func key(_ web: WKWebView, on stage: NSView) -> Key {
        let dark = stage.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        return Key(url: web.url, size: stage.bounds.size,
                   scale: stage.window?.backingScaleFactor ?? 2,
                   zoom: web.pageZoom, magnification: web.magnification, dark: dark,
                   y: (web as? PageView)?.scrollTop ?? 0)
    }
}

extension Browser {
    /// `coming`'s page on screen at once from its last frame, on the stage
    /// the page in front has now, called by a pick or a change of space
    /// before anything of the switch is written: the flush then commits the
    /// still alone, where after the writes AppKit's display cycle would run
    /// SwiftUI's whole pass for the switch inside it (StageView.early).
    /// Nothing happens without a still for exactly that stage, or with a
    /// pair on screen or coming.
    @discardableResult
    func showEarly(_ coming: Tab) -> Bool {
        guard PageStills.on else { return false }
        let shown = StageView.early(from: active, to: coming,
                        single: stagePair == nil && !splitBook.frozen && stages.compactMap { $0 }.count == 1 && pair(of: coming.id) == nil)
        // Which stills to keep whole, once the switch is done.
        #if PHANTOM_RUST
        PageStills.shared.scheduleFit(for: self)
        #else
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            PageStills.shared.keepNear(self.stillsNear)
        }
        #endif
        return shown
    }

    /// The tabs a switch is likely to go to next: the row on screen and the
    /// page left in front of each space either side of this one, which two
    /// fingers or ⌃N reach next (PageStills.keepNear).
    var stillsNear: Set<Tab.ID> {
        #if PHANTOM_RUST
        var near = browserCore.near(tabs, active: activeID, pair: stagePair)
        #else
        var near = Set(tabs.map(\.id))
        #endif
        let order = turnOrder.map(\.id)
        if let here = order.firstIndex(of: spaceID), order.count > 1 {
            for step in [-1, 1] {
                let id = order[(here + step + order.count) % order.count]
                if let active = parked[id]?.active { near.insert(active) }
            }
        }
        return near
    }
}
