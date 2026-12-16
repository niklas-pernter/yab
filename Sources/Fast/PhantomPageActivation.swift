#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Query native state only when the preceding checks allow it. In
/// particular, an engine check can change a spare's configuration and the
/// extension lookup can create a controller. Both stay behind store checks.
@MainActor
enum PhantomPageActivation {
    enum Pick: UInt8 {
        case ignore, mail, cancel, handoff, activate
    }

    static func pick(mail: Bool, current: @autoclosure () -> Bool, pending: @autoclosure () -> Bool,
                     asleep: @autoclosure () -> Bool) -> Pick {
        let same = !mail && current()
        let action = phantom_page_pick(mail, same, same && pending(), !mail && !same && asleep())
        return Pick(rawValue: action) ?? .ignore
    }

    static func frame(early: Bool) -> PhantomPageFrame {
        phantom_page_frame(early, Narrow.deferSwitch)
    }

    static func delay(initial: Bool, fast: @autoclosure () -> Bool, override: TimeInterval? = nil) -> TimeInterval {
        phantom_spare_schedule(initial, override == nil && fast(), override != nil, override ?? 0)
    }

    static func renew(hidden: Bool, saving: @autoclosure () -> Bool, reaching: @autoclosure () -> Bool) -> PhantomRenewal {
        let thrift = !hidden && saving()
        return phantom_spare_renew(hidden, thrift, !hidden && !thrift && reaching())
    }

    static func canTake(_ url: URL) -> Bool {
        let configured = Browser.extensionConfiguration(for: url) != nil
        return phantom_wake_related(false, configured, !configured && ArtifactPages.isPage(url), nil, 0)
    }

    static func canBorrow(_ url: URL) -> Bool {
        let configured = Browser.extensionConfiguration(for: url) != nil
        var scheme = configured ? "" : (url.scheme ?? "")
        return scheme.withUTF8 { phantom_wake_related(true, configured, false, $0.baseAddress, $0.count) }
    }
}
#endif
