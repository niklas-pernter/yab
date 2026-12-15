#if PHANTOM_RUST
import Foundation
import WebKit
import PhantomTabs

/// Each extension controller has its own index. The caller applies profile,
/// private browsing and unopened-tab checks before making any claim.
@MainActor
final class PhantomExtensions {
    struct Claims {
        fileprivate var items: [PhantomClaim] = []

        mutating func append(_ tab: UUID, in window: UUID, link: Bool) {
            items.append(PhantomClaim(window: PhantomID(bytes: window.uuid),
                                      tab: PhantomID(bytes: tab.uuid), link: link))
        }
    }

    enum Event: Equatable {
        case close(UUID)
        case open(Int)
        case move(UUID, slot: Int, source: UUID, index: Int, within: Bool)
        case activate(UUID, from: UUID?, to: UUID?)
        case change(UUID, WKWebExtension.TabChangedProperties)
    }

    private let handle = phantom_ext_new()!
    deinit { phantom_ext_free(handle) }

    var row: Bool { phantom_ext_row(handle, false) }
    func rowChanged() { _ = phantom_ext_row(handle, true) }

    func activated(in window: UUID, from old: UUID?, to next: UUID?) {
        phantom_ext_activate(handle, PhantomID(bytes: window.uuid),
                             PhantomID(bytes: (old ?? window).uuid), old != nil,
                             PhantomID(bytes: (next ?? window).uuid), next != nil)
    }

    func changed(_ id: UUID, _ properties: WKWebExtension.TabChangedProperties) {
        phantom_ext_changed(handle, PhantomID(bytes: id.uuid), properties.rawValue)
    }

    func home(_ tab: UUID) -> UUID? {
        var key = PhantomID()
        guard phantom_ext_home(handle, PhantomID(bytes: tab.uuid), &key) else { return nil }
        return UUID(uuid: key.bytes)
    }

    func tabs(_ key: UUID) -> [UUID] {
        var count = 0
        let ids = phantom_ext_tabs(handle, PhantomID(bytes: key.uuid), &count)
        return UnsafeBufferPointer(start: ids, count: count).map { UUID(uuid: $0.bytes) }
    }

    func close(_ key: UUID) -> [UUID] {
        let ids = tabs(key)
        phantom_ext_close(handle, PhantomID(bytes: key.uuid))
        return ids
    }

    func place(_ claims: Claims, order: [UUID]) -> [Event] {
        let windows = order.map { PhantomID(bytes: $0.uuid) }
        let batch = phantom_ext_place(handle, windows, windows.count, claims.items, claims.items.count)
        return events(batch)
    }

    func drain(order: [UUID]) -> (row: Bool, events: [Event]) {
        let windows = order.map { PhantomID(bytes: $0.uuid) }
        let batch = phantom_ext_drain(handle, windows, windows.count)
        return (batch.row, events(batch))
    }

    /// Finish copying before invoking WebKit. Delivery can synchronously
    /// cause a new placement or property update on this controller.
    private func events(_ batch: PhantomExtensionEvents) -> [Event] {
        defer { phantom_ext_release(batch) }
        return UnsafeBufferPointer(start: batch.data, count: batch.count).map { e in
            let tab = UUID(uuid: e.tab.bytes)
            switch e.kind {
            case 1: return .close(tab)
            case 2: return .open(e.slot)
            case 3:
                let source = UUID(uuid: e.previous.bytes)
                return .move(tab, slot: e.slot, source: source, index: e.index, within: source == UUID(uuid: e.window.bytes))
            case 4:
                return .activate(UUID(uuid: e.window.bytes), from: e.from ? UUID(uuid: e.previous.bytes) : nil,
                                 to: e.to ? tab : nil)
            case 5: return .change(tab, .init(rawValue: e.properties))
            default: preconditionFailure("Unknown extension event")
            }
        }
    }
}
#endif
