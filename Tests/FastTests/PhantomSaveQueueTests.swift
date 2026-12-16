#if PHANTOM_RUST
import Foundation
import Testing
@testable import Fast

@Suite(.serialized)
struct PhantomSaveQueueTests {
    private let primary = URL(fileURLWithPath: "/test/primary/session.json")
    private let secondary = URL(fileURLWithPath: "/test/secondary/session.json")

    private func shape(_ value: Int) -> Session.Shape {
        Session.Shape(tabs: [Session.Entry(url: "https://session.test/\(value)", title: "\(value)")], active: 0)
    }

    /// An intentionally suspended serial queue lets all requests arrive
    /// before pickup. No test opens a real file or a browser.
    @Test func oneSavePerFileAndImmediateReadsForAQueuedBurst() {
        let disk = DispatchQueue(label: "phantom.test.session.burst")
        let saves = PhantomSaveQueue(queue: disk)
        disk.suspend()
        var landed: [String] = []
        for n in 0..<200 {
            let file = n.isMultiple(of: 2) ? primary : secondary
            saves.submit(file: file, shape: shape(n), recovery: false, wait: false) { row in
                landed.append(row.tabs[0].title)
                return true
            }
        }
        #expect(saves.pending(primary)?.tabs[0].title == "198")
        #expect(saves.pending(secondary)?.tabs[0].title == "199")
        disk.resume()
        saves.sync {}
        #expect(landed == ["198", "199"])
        #expect(saves.pending(primary) == nil)
        #expect(saves.pending(secondary) == nil)
    }

    @Test func failedNewestSnapshotFallsBackToNewestValidRow() {
        let disk = DispatchQueue(label: "phantom.test.session.fallback")
        let saves = PhantomSaveQueue(queue: disk)
        disk.suspend()
        var attempts: [String] = []
        for n in 1...4 {
            saves.submit(file: primary, shape: shape(n), recovery: false, wait: false) { row in
                attempts.append(row.tabs[0].title)
                return n <= 2
            }
        }
        disk.resume()
        saves.sync {}
        #expect(attempts == ["4", "3", "2"])
        #expect(saves.pending(primary) == nil)
    }

    @Test func aRecoveryClearSeparatesEarlierAndLaterSaves() {
        let disk = DispatchQueue(label: "phantom.test.session.recovery")
        let saves = PhantomSaveQueue(queue: disk)
        disk.suspend()
        var landed: [String] = []
        for n in 1...5 {
            saves.submit(file: primary, shape: shape(n), recovery: n == 3, wait: false) { row in
                landed.append(row.tabs[0].title)
                return true
            }
        }
        disk.resume()
        saves.sync {}
        #expect(landed == ["2", "3", "5"])
        saves.submit(file: primary, shape: shape(6), recovery: false, wait: true) { row in
            landed.append(row.tabs[0].title)
            return true
        }
        #expect(landed.last == "6")
        #expect(saves.pending(primary) == nil)
    }

    @Test func aNewWriteWhileLandingIsReadableAndCannotBeClearedByTheOldOne() {
        let saves = PhantomSaveQueue()
        let entered = DispatchSemaphore(value: 0), proceed = DispatchSemaphore(value: 0)
        let newer = DispatchSemaphore(value: 0), finish = DispatchSemaphore(value: 0)
        saves.submit(file: primary, shape: shape(1), recovery: false, wait: false) { _ in
            entered.signal()
            proceed.wait()
            return true
        }
        defer { proceed.signal(); finish.signal() }
        #expect(entered.wait(timeout: .now() + 5) == .success)
        saves.submit(file: primary, shape: shape(2), recovery: false, wait: false) { _ in
            newer.signal()
            finish.wait()
            return true
        }
        #expect(saves.pending(primary)?.tabs.first?.title == "2")
        proceed.signal()
        #expect(newer.wait(timeout: .now() + 5) == .success)
        #expect(saves.pending(primary)?.tabs.first?.title == "2")
        finish.signal()
        saves.sync {}
        #expect(saves.pending(primary) == nil)
    }
}
#endif
