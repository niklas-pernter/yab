#if PHANTOM_RUST
import AppKit
import PhantomTabs

/// Each parked ColumnPage owns its immutable Rust snapshot. Nothing here
/// keeps a Tab, a WebKit view, a terminal session or a Browser alive.
private final class ParkedSnapshot: Equatable {
    let handle: OpaquePointer
    init(_ handle: OpaquePointer) { self.handle = handle }
    deinit { phantom_parked_free(handle) }
    static func == (lhs: ParkedSnapshot, rhs: ParkedSnapshot) -> Bool { lhs === rhs }
}

struct PhantomParkedKey: Equatable {
    fileprivate let snapshot: ParkedSnapshot
    fileprivate let pins: [String]
    fileprivate let space: UUID
    fileprivate let name: String
    fileprivate let icon: String
    fileprivate let folderVersion: Int
    fileprivate let open: Set<String>
    fileprivate let whole: Set<String>
    fileprivate let folded: Bool
    fileprivate let width: CGFloat
    fileprivate let density: Density
    fileprivate let names: Bool
    fileprivate let plated: Bool
    fileprivate let plate: SpacePlateRouting.Plate
    fileprivate let look: ColumnPages.Look
    fileprivate let terminal: Bool
    fileprivate let workspacesShut: Bool
    fileprivate let workspaces: [Space]
}

@MainActor
final class PhantomParkedPages {
    // Scratch only, shared by this column's prewarm and slide paths.
    private var cells: [PhantomParkedCell] = []
    private var pairs: [PhantomPair] = []

    func key(_ row: Parked, travelling: [Tab], space: Space, browser: Browser, look: ColumnPages.Look,
             previous: PhantomParkedKey?) -> PhantomParkedKey {
        var pins: [String] = []
        cells.reserveCapacity(row.tabs.count + travelling.count)
        func append(_ tabs: [Tab]) {
            for tab in tabs {
                let nest = tab.nest, pin = tab.pin
                if let pin { pins.append(pin) }
                cells.append(PhantomParkedCell(
                    id: PhantomID(bytes: tab.id.uuid),
                    nest: nest.map { PhantomID(bytes: $0.id.uuid) } ?? PhantomID(),
                    object: UInt(bitPattern: ObjectIdentifier(tab)),
                    folder: nest.map { UInt(bitPattern: ObjectIdentifier($0)) } ?? 0,
                    pinned: pin != nil, kept: tab.kept, open: nest?.open == true))
            }
        }
        append(row.tabs)
        append(travelling)
        pairs.reserveCapacity(row.pairs.count)
        for pair in row.pairs {
            pairs.append(PhantomPair(first: PhantomID(bytes: pair.first.uuid), second: PhantomID(bytes: pair.second.uuid)))
        }
        let active = row.active.map { PhantomID(bytes: $0.uuid) } ?? PhantomID()
        let result = phantom_parked_probe(previous?.snapshot.handle, cells, cells.count, row.tabs.count,
                                          pairs, pairs.count, active, row.active != nil)
        cells.removeAll(keepingCapacity: true)
        pairs.removeAll(keepingCapacity: true)
        // Rust returns no replacement only when the previous snapshot matches.
        let snapshot = result.replacement.map(ParkedSnapshot.init) ?? previous!.snapshot
        let front: Tab?
        if row.tabs.indices.contains(result.front) { front = row.tabs[result.front] }
        else if travelling.indices.contains(result.front - row.tabs.count) { front = travelling[result.front - row.tabs.count] }
        else { front = nil }

        let plate = SidePlate.extensionPlate(in: browser, space: space.id, tab: front, shown: browser.sidePlated(row))
        let folders = browser.folderBook
        return PhantomParkedKey(snapshot: snapshot, pins: pins, space: space.id, name: space.name, icon: space.icon,
                                folderVersion: folders.version, open: folders.open, whole: folders.whole,
                                folded: folders.isShut(space.id, in: browser), width: browser.prefs.sideWidth,
                                density: Density.current, names: browser.namesSpaces, plated: browser.sidePlated,
                                plate: plate, look: look, terminal: browser.inTerminal(space.id),
                                workspacesShut: space.isTerminal && browser.workspacesShut,
                                workspaces: space.isTerminal ? browser.workspaces : [])
    }
}
#endif
