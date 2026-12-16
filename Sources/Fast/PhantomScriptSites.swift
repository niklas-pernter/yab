#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// One index for an installed library. No sign-in choice, tab, page URL
/// or script value is retained here. A trial doesn't use this index.
@MainActor
final class PhantomScriptSites {
    struct Prepared {
        let inPage: Bool
        let revision: String
    }

    private final class Store {
        let handle: OpaquePointer?
        init(_ handle: OpaquePointer?) { self.handle = handle }
        deinit { phantom_script_sites_free(handle) }
    }

    private let store: Store
    private var prepared: [Prepared?]

    init(_ scopes: [[Userscript.Scope]]) {
        var bytes: [UInt8] = []
        var entries: [PhantomScriptScope] = []
        for (slot, rules) in scopes.enumerated() {
            for scope in rules {
                let kind: UInt8
                switch scope {
                case .everywhere: kind = 0
                case .site(let site): kind = 1; bytes.append(contentsOf: site.utf8)
                case .written(let stem): kind = 2; bytes.append(contentsOf: stem.utf8)
                }
                entries.append(PhantomScriptScope(slot: slot, end: bytes.count, kind: kind))
            }
        }
        store = Store(phantom_script_sites_new(bytes, bytes.count, entries, entries.count, scopes.count))
        prepared = Array(repeating: nil, count: scopes.count)
    }

    /// A nil result means the native string matcher must decide, e.g.
    /// for a host whose grapheme boundaries require Unicode handling.
    func candidates(on host: String?) -> [Int]? {
        guard let handle = store.handle else { return nil }
        var text = host?.lowercased() ?? ""
        return withExtendedLifetime(store) {
            text.withUTF8 { bytes in
                let hits = phantom_script_sites_lookup(handle, bytes.baseAddress, bytes.count, host != nil)
                guard hits.supported else { return nil }
                // Copy just the matched slots before native script creation.
                return Array(UnsafeBufferPointer(start: hits.slots, count: hits.count))
            }
        }
    }

    func prepare(_ script: Userscript, at slot: Int) -> Prepared {
        if let cached = prepared[slot] { return cached }
        let value = Prepared(inPage: script.inPage, revision: Userscripts.revision(script))
        prepared[slot] = value
        return value
    }
}
#endif
