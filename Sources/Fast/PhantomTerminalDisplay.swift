#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Only the session owns the text. The display planner remembers which
/// process set a window title and which completion the user has seen.
struct PhantomTerminalDisplay {
    enum Source: UInt8 { case folder, report, window, agent, command }

    struct Presentation: Equatable {
        let title: Source
        let pose: FacePose?
        let running: Bool
        let unseen: Bool
    }

    private var state = PhantomDisplayState()

    func needsRefresh(group: Int32, command: Bool, titleChanged: Bool,
                      assigning: Bool = false, status: PhantomTerminals.State? = nil) -> Bool {
        phantom_watch_refresh(state, group, status?.rawValue ?? state.state, command, assigning, titleChanged)
    }

    static func cleaned(_ raw: String?, matching previous: String?) -> String? {
        guard var input = raw else { return nil }
        if var old = previous {
            let same = input.withUTF8 { bytes in
                old.withUTF8 { displayed in
                    phantom_display_same_title(bytes.baseAddress, bytes.count, displayed.baseAddress, displayed.count) {
                        PhantomTerminals.titleClass($0)
                    }
                }
            }
            if same { return old }
        }
        return PhantomTerminals.cleanTitle(input)
    }

    private static func text(_ value: String?) -> UInt8 {
        guard let value else { return 0 }
        return value.isEmpty ? 1 : 2
    }

    mutating func update(group: Int32, command: String?, agent: Bool, said: String?, assigning: Bool,
                         report: String?, status: PhantomTerminals.State, inFront: @autoclosure () -> Bool) -> Presentation {
        let event = PhantomDisplayEvent(group: group, state: status.rawValue, command: Self.text(command),
                                        report: Self.text(report), assigning: assigning, said: said?.isEmpty == false, agent: agent)
        var result = phantom_display_event(&state, event, false)
        // A live window lookup is only necessary for an outstanding result.
        if result.unseen && inFront() { result = phantom_display_event(&state, event, true) }
        return Presentation(title: Source(rawValue: result.title) ?? .folder,
                            pose: PhantomTerminals.face(result.pose), running: result.running, unseen: result.unseen)
    }
}
#endif
