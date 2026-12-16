import Foundation
import SwiftUI
import Testing
@testable import Fast

/// The pins every space shares standing still over the column's row of
/// spaces as it slides (SpacePager.hold, docs/shared-pins.md): when they
/// do, and the window onto the row starting under them.
struct PagerStageTests {
    @Test func keysAndReversingSwipesUseTheSameTerminalBoundary() {
        // Regular space, Mail, Terminal, Workspace 1, Workspace 2.
        let click = SpacePager.headerRoute(count: 5, home: 4, from: 4, toward: 2, terminal: 2, mail: 1)
        #expect(click.places == 2...4)
        #expect(click.word && !click.doors)
        let swipe = SpacePager.headerRoute(count: 5, home: 2, from: 2, toward: 3, terminal: 2, mail: 1)
        #expect(swipe.word && !swipe.doors)
        let reverse = SpacePager.headerRoute(count: 5, home: 2, from: 2, toward: 1, terminal: 2, mail: 1)
        #expect(!reverse.word && reverse.doors)
        let pastLast = SpacePager.headerRoute(count: 5, home: 4, from: 4, toward: 5, terminal: 2, mail: 1)
        #expect(pastLast.word && !pastLast.doors)
        #expect(pastLast.places == 4...4)
    }

    @MainActor @Test func picturedWorkspacesSlideUnderOneLiveTerminalHeader() throws {
        // Red marks each picture's Terminal title, green its workspace
        // name. Only the live column should show red through the cut.
        _ = NSApplication.shared
        let box = CGRect(x: 0, y: 0, width: 80, height: 120)
        let window = NSWindow(contentRect: box, styleMask: .borderless, backing: .buffered, defer: false)
        func context() throws -> CGContext {
            try #require(CGContext(data: nil, width: 80, height: 120, bitsPerComponent: 8, bytesPerRow: 320,
                                   space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        }
        func picture(_ edge: Int) throws -> CGImage {
            let canvas = try context()
            canvas.setFillColor(red: 1, green: 0, blue: 0, alpha: 1)
            canvas.fill(CGRect(x: 0, y: 120 - edge, width: 80, height: 10))
            canvas.setFillColor(red: 0, green: 1, blue: 0, alpha: 1)
            canvas.fill(CGRect(x: 0, y: 110 - edge, width: 80, height: 10))
            return try #require(canvas.makeImage())
        }
        let stage = PagerStage(band: box, picture: try picture(30), scale: 1)
        stage.frame = box
        window.contentView = stage
        stage.adopt(picture: try picture(50), scale: 1, at: 1, index: 1)
        stage.terminalEdge(50, at: 1)
        stage.slide(-40)
        func colors() throws -> (red: Int, green: Int) {
            stage.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            let output = try context()
            defer { withExtendedLifetime(output) {} }
            output.clear(box)
            try #require(stage.layer).render(in: output)
            let bytes = try #require(output.data).assumingMemoryBound(to: UInt8.self)
            var red = 0, green = 0
            for i in stride(from: 0, to: 120 * 320, by: 4) {
                if bytes[i] != 0 { red += 1 }
                if bytes[i + 1] != 0 { green += 1 }
            }
            return (red, green)
        }
        // Original picture route. Two half-width copies slide with their pages.
        #expect(try colors().red == 800)
        stage.hold(0, word: 30)
        #expect(stage.rowWindow.minY == 30)
        let held = try colors()
        #expect(held.red == 0)
        #expect(held.green == 800)
        // A different plate moves the live header at selection, before landing.
        stage.hold(0, word: 50)
        #expect(try colors().red == 0)
        #expect(try colors().green == 800)
        // Reverse out of Terminal. Each page carries its own header again.
        stage.hold(0)
        #expect(stage.rowWindow == box)
        #expect(try colors().red == 800)
    }

    @Test func thePinsStandStillOnlyOverPagesThatShowTheSameOnes() {
        let gmail = UUID(), calendar = UUID(), own = UUID()
        let pins: [Int: [UUID]] = [0: [gmail, calendar], 1: [gmail, calendar], 2: [gmail, calendar], 3: [own], 4: []]
        #expect(SpacePager.stands(pins, home: 0, over: 0...2))
        #expect(SpacePager.stands(pins, home: 1, over: 0...2))
        // Past a space with pins of its own, or Mail's with none.
        #expect(!SpacePager.stands(pins, home: 0, over: 0...3))
        #expect(!SpacePager.stands(pins, home: 2, over: 2...3))
        #expect(!SpacePager.stands(pins, home: 3, over: 3...4))
        // A page not drawn yet: they go with the pages, as before.
        #expect(!SpacePager.stands(pins, home: 0, over: 0...5))
        // No pins on screen: nothing to stand still.
        #expect(!SpacePager.stands([0: [], 1: []], home: 0, over: 0...1))
        // Another order is another grid.
        #expect(!SpacePager.stands([0: [gmail, calendar], 1: [calendar, gmail]], home: 0, over: 0...1))
    }

    @MainActor @Test func theRowsWindowStartsUnderThePinsWhileTheyStandStill() throws {
        let band = CGRect(x: 0, y: 90, width: 228, height: 500)
        let context = try #require(CGContext(data: nil, width: 4, height: 4, bitsPerComponent: 8, bytesPerRow: 0,
                                             space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        let picture = try #require(context.makeImage())
        let stage = PagerStage(band: band, picture: picture, beside: picture, scale: 2, top: 0, height: 700, rim: 1)
        stage.add(page: Color.clear, at: 1, index: 1)
        let page = try #require(stage.pages[1]?.frame)
        #expect(stage.rowWindow == band.insetBy(dx: 1, dy: 0))
        stage.hold(60)
        #expect(stage.cut == 60)
        #expect(stage.rowWindow == CGRect(x: 1, y: 150, width: 226, height: 440))
        // The pages where they were: only the window onto them moved.
        #expect(stage.pages[1]?.frame == page)
        stage.hold(0)
        #expect(stage.rowWindow == band.insetBy(dx: 1, dy: 0))
    }
}
