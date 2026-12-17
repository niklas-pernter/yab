import Foundation
import Testing
@testable import Fast

@MainActor
struct PhantomReportTests {
    @Test func spinnerTitlesPreserveUnicodeAndStripControls() {
        let cases = ["", "  ", "\u{0}  ✓  ", " ⠸ \u{2066} Code \u{202e}review", "  ★ ✓ \u{7f}done ✅ ",
                     "⚡\u{fe0f} Deploy", "⠤ 中文 🧰", "e\u{301} + é", "\u{1b}abc\n\t", " \u{85} \u{200d}#123",
                     "مرحبا \u{202a}agent\u{202c}", String(repeating: "▶  \u{0} ", count: 200) + "run"]
        for text in cases {
            #expect(TerminalSession.plain(text).utf8.elementsEqual(TerminalSession.plainInSwift(text).utf8))
        }
        for start in stride(from: 0, through: 0x10FFFF, by: 1009) {
            guard let scalar = Unicode.Scalar(start) else { continue }
            let text = "  \(scalar) \u{0}\(scalar)word \u{1b} \(scalar)"
            #expect(TerminalSession.plain(text).utf8.elementsEqual(TerminalSession.plainInSwift(text).utf8))
        }
    }

    #if PHANTOM_RUST
    @Test func aPromptOnlyDecodesChangedFolders() {
        func sample(_ bytes: [UInt8], previous: String) -> String? {
            bytes.withUnsafeBytes { PhantomTerminals.changedFolder($0, matching: previous) }
        }
        let directory = "/home/東京"
        #expect(sample(Array((directory + "\0ignored").utf8), previous: directory) == nil)
        #expect(sample(Array((directory + "/project\0").utf8), previous: directory) == directory + "/project")
        #expect(sample(Array((directory + "\0").utf8), previous: directory + "/project") == directory)
        #expect(sample([47, 255, 0, 12], previous: directory) == "/\u{FFFD}")
        #expect(sample(Array("/café".utf8), previous: "/other") == "/café")
    }

    @Test func processNamesCountEmptyArgumentsAndIgnoreTheEnvironment() {
        func sample(_ argc: Int32, _ words: String) -> (command: String, agent: String?) {
            var bytes = withUnsafeBytes(of: argc) { Array($0) }
            bytes += "/usr/bin/node\0\0\0".utf8
            bytes += words.utf8
            return PhantomTerminals.program(bytes)
        }
        let wrapped = sample(4, "node\0/bin/CODEX.js\0\0/tmp/review/\0PRIVATE_VALUE=ignored\0")
        #expect(wrapped.command == "node CODEX.js  review")
        #expect(wrapped.agent == "codex")
        #expect(sample(1, "/bin/claude\0").agent == "claude")
        #expect(sample(2, "node\0/bin/gemini.js\0").agent == "gemini")
        #expect(sample(2, "/Users/me/.local/bin/agy\0resume\0").agent == "agy")
        #expect(sample(2, "bash\0/opt/AGY\0").agent == "agy")
        #expect(sample(2, "npx\0@anthropic-ai/claude-code\0").agent == "claude")
        #expect(sample(2, "npx\0@openai/codex\0").agent == "codex")
        #expect(sample(2, "cat\0codex.js\0").agent == nil)
        #expect(sample(2, "echo\0agy\0").agent == nil)
        #expect(sample(1, "bash\0agy\0").agent == nil)
        #expect(TerminalSession.agents["agy"] == "Antigravity")
        #expect(sample(3, "echo\0done\0claude\0").agent == nil)
        #expect(sample(-1, "node\0").command.isEmpty)
        #expect(sample(2, "node\0partial").command.isEmpty)
    }

    @Test func pendingCompletionIsTheOnlyStatusThatNeedsAWindowLookup() {
        typealias State = PhantomTerminals.State
        let states: [State] = [.absent, .blocked, .failed, .done, .working, .idle]
        for old in states {
            for next in states {
                for unseen in [false, true] {
                    for active in [false, true] {
                        var checks = 0
                        func inFront() -> Bool { checks += 1; return active }
                        let pending = unseen || (old != next && (next == .failed || next == .done))
                        let actual = PhantomTerminals.needsVisit(previous: old, current: next, running: true,
                                                                unseen: unseen, inFront: inFront())
                        #expect(actual == (pending && !active))
                        #expect(checks == (pending ? 1 : 0))
                    }
                }
            }
        }
    }

    @Test func measureSpinnerTitles() {
        guard ProcessInfo.processInfo.environment["YAB_REPORT_BENCH"] == "1" else { return }
        let inputs = ["⠇ Waiting for review", "⠙ Building package", "Run git status", "⠋ Processing 18 files 🧰",
                      "✳ Deploying\u{200d} changes", "⠷ 読み込み中", "Test\t target \u{202e}1", "⠙ Editing Sources/Fast"]
        func run(_ clean: (String) -> String) -> (Int, Double) {
            var total = 0
            let start = DispatchTime.now().uptimeNanoseconds
            for _ in 0..<4_096 {
                for text in inputs { total += clean(text).utf8.count }
            }
            return (total, Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6)
        }
        var before = [Double](), after = [Double]()
        for i in 0...5 {
            let plain = i.isMultiple(of: 2)
            let a = run(plain ? TerminalSession.plainInSwift : TerminalSession.plain)
            let b = run(plain ? TerminalSession.plain : TerminalSession.plainInSwift)
            #expect(a.0 == b.0)
            if i == 0 { continue }
            before.append(plain ? a.1 : b.1)
            after.append(plain ? b.1 : a.1)
        }
        print("REPORT_BENCH 32768 titles ms before \(before) after \(after)")
    }
    #endif
}
