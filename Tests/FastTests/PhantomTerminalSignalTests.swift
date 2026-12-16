#if PHANTOM_RUST
import AppKit
import Testing
@testable import SwiftTerm

@MainActor
struct PhantomTerminalSignalTests {
    @MainActor private final class Host: LocalProcessTerminalViewDelegate {
        var state: TerminalProgramStatusState?
        func sizeChanged(source: LocalProcessTerminalView, newCols: Int, newRows: Int) {}
        func setTerminalTitle(source: LocalProcessTerminalView, title: String) {}
        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
        func processTerminated(source: TerminalView, exitCode: Int32?) {}
        func programStatusChanged(source: TerminalView, records: [TerminalProgramStatus]) {
            state = records.first?.state
        }
    }

    private func drain() async {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }

    @Test func detachedOutputReachesScrollbackAndAgentWithoutAFrame() async throws {
        let view = LocalProcessTerminalView(frame: CGRect(x: 0, y: 0, width: 440, height: 160))
        defer { view.updateUiClosed() }
        let host = Host()
        view.processDelegate = host
        view.deferHiddenPresentation()
        let driver = try #require(view.frameDriver)
        driver.bind(to: nil)
        await drain()
        try #require(driver.isVisibilitySuspended)
        driver.resetCounters()

        view.feed(text: "start-marker\r\n\u{1b}]7501;state=working:app=codex\u{7}")
        await drain()
        #expect(host.state == .working)
        view.feed(text: String(repeating: "more output\r\n", count: 40))
        view.feed(text: "end-marker\r\n\u{1b}]7501;state=done:app=codex\u{7}")
        await drain()
        #expect(host.state == .done)
        let buffer = String(decoding: view.getBufferAsData(), as: UTF8.self)
        #expect(buffer.contains("start-marker") && buffer.contains("end-marker"))
        #expect(driver.currentCounters.deliveries == 0)
        #expect(driver.currentCounters.frames == 0)
    }

    @Test func attachedDriverPaintsOnceAndShutdownCannotRestartIt() async {
        let source = ManualTickSource()
        let driver = FrameDriver(tickSource: source)
        driver.setWindowAttachedOnMain(false)
        driver.markDirty()
        await drain()
        driver.markDirty()
        await drain()
        #expect(driver.currentCounters.deliveries == 0)
        driver.setWindowAttachedOnMain(true)
        source.tick()
        #expect(driver.currentCounters.frames == 1)
        driver.setVisibilityOnMain(visible: false)
        driver.markDirty()
        driver.signal.requestShutdown()
        await drain()
        driver.setVisibilityOnMain(visible: true)
        driver.markDirty()
        source.tick()
        await drain()
        #expect(driver.currentCounters.frames == 1)
    }
}
#endif
