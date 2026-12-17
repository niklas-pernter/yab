import AppKit
#if PHANTOM_RUST
import PhantomTabs
#endif
import SwiftUI

// Terminal: a space of its own, always there and always the last in the
// foot's row, and the only one with spaces inside it, its workspaces.
//
// Terminal's own page works as any space does: tabs and terminals with no
// workspace at all. Over them it lists its workspaces. Each workspace is a
// page beside it, a column wide, with a name and rows of its own.
//
// The row of pages a change of space slides (SpacePager) is your spaces,
// then Terminal, then its workspaces: a swipe goes one page along it, so
// back from the first workspace is Terminal's page, and back from there
// the space before. The word Terminal stands still over the workspaces as
// they slide under it, their marks at its end, each the state of the
// agents inside. With the fingers on the word, or anywhere over it, a
// swipe goes along your spaces instead: from any workspace to the space
// before Terminal (Browser.skipsWorkspaces).
//
// A pull past the last page makes a workspace: the disc a page's swipe back
// has, at the column's edge, its ring wound by the fingers, armed at
// `Swipe.arm` (TerminalPull, SpacePager.follow). It is called Workspace and
// its number until it is named.
//
// Workspaces are spaces in the saved list (`Space.workspace`), so their
// rows are kept, parked and restored as any space's. They are in no menu of
// spaces.

@MainActor
enum TerminalSpace {
    /// The setting `terminal.space` false takes it away: its tabs stay in
    /// their files for when it is back.
    static let on: Bool = Store.settings.object(forKey: "terminal.space") as? Bool ?? true
    /// A workspace wears no icon of its own: its mark is its state.
    nonisolated static let icon = "apple.terminal"
    /// How far the fingers pull past the last page before letting go makes
    /// a workspace: a page's swipe back's.
    static let arm = Swipe.arm

    /// What a workspace is called until it is named: the first number free.
    static func name(among names: [String]) -> String {
        let taken = Set(names)
        return (1...).lazy.map { "Workspace \($0)" }.first { !taken.contains($0) } ?? "Workspace"
    }

    nonisolated static func unnamed(_ name: String) -> Bool {
        name.hasPrefix("Workspace ") && Int(name.dropFirst(10)) != nil
    }

    /// How an agent's state ranks for its workspace's mark: one that asks
    /// before one at work, then one that could not finish, then one done.
    nonisolated static func rank(_ pose: FacePose?) -> Int {
        switch pose {
        case .hand: return 0
        case .stuck: return 1
        case .think: return 2
        case .done: return 3
        case nil: return 9
        default: return 4
        }
    }

    nonisolated static func said(_ pose: FacePose?) -> String {
        switch pose {
        case .hand: return "Needs you"
        case .stuck: return "Couldn\u{2019}t finish"
        case .done: return "Done"
        case nil: return ""
        default: return "At work"
        }
    }
}

extension Space {
    static let terminalID = UUID(uuidString: "00000000-0000-0000-0000-00000007E121")!
    var isTerminal: Bool { id == Space.terminalID }
    static var terminal: Space { Space(id: terminalID, name: "Terminal", icon: TerminalSpace.icon, ownSignIns: false) }
}

extension Browser {
    func inTerminal(_ id: UUID) -> Bool {
        TerminalSpace.on && (id == Space.terminalID || spaces.contains { $0.id == id && $0.workspace == true })
    }

    var inTerminal: Bool { inTerminal(spaceID) }

    var workspaces: [Space] { TerminalSpace.on ? spaces.filter { $0.workspace == true } : [] }

    /// A tab can be sent from one of the window's pages to another: among
    /// your spaces, or, with spaces off, between your one space, Terminal
    /// and its workspaces.
    var sendsTabs: Bool { spacesShown || (TerminalSpace.on && windowPurpose == .normal && !blank) }
    /// Where a tab can be sent, as Move to Space lists them.
    var sendPlaces: [Space] { spacesShown ? spaces : turnOrder.filter { $0.id != Space.mailID } + workspaces }

    /// The space on screen as the foot's row and ⌃1 to ⌃9 count it: Terminal
    /// for every one of its pages.
    var turnPlace: UUID { inTerminal ? Space.terminalID : spaceID }

    /// The pages a change of space slides along, in their order: your
    /// spaces, Terminal, its workspaces. Out of a workspace along your
    /// spaces (`skipsWorkspaces`), the workspace stands in Terminal's place
    /// and the others are left out.
    var pageOrder: [Space] {
        #if PHANTOM_RUST
        guard windowPurpose == .normal else { return [space] }
        return terminalOrder(pages: true)
        #else
        var order = turnOrder
        guard let last = order.indices.last, order[last].isTerminal else { return order }
        if skipsWorkspaces, inTerminal { order[last] = space } else { order += workspaces }
        return order
        #endif
    }

    @discardableResult
    func addWorkspace(show: Bool = true) -> UUID? {
        guard TerminalSpace.on, windowPurpose == .normal, !blank else { return nil }
        var made = Space(id: UUID(), name: TerminalSpace.name(among: workspaces.map(\.name)), icon: TerminalSpace.icon, ownSignIns: false)
        made.workspace = true
        let at = (spaces.lastIndex { $0.isTerminal || $0.workspace == true } ?? spaces.count - 1) + 1
        spaces.insert(made, at: at)
        Spaces.sharing.insert(made.id)
        Spaces.write(spaces)
        if show {
            SpacePaging.landing = SpacePaging.arrival
            defer { SpacePaging.landing = nil }
            switchSpace(to: made.id)
            ColumnPages.of(self)?.pages[made.id]?.trail()
        }
        return made.id
    }

    /// A workspace to another place among the workspaces: the marks, the
    /// rows on Terminal's page and the pages a swipe goes through follow.
    func moveWorkspace(_ id: UUID, to index: Int) {
        #if PHANTOM_RUST
        guard TerminalSpace.on, let place = PhantomTerminals.workspaceDrop(spaces, moving: id, to: index) else { return }
        #else
        let order = workspaces
        guard order.contains(where: { $0.id == id }), order.indices.contains(index), let place = spaces.firstIndex(where: { $0.id == order[index].id }) else { return }
        #endif
        moveSpace(id, to: place)
    }

    /// A workspace closed: asked first while it has anything in it, since
    /// its terminals end with it.
    func closeWorkspace(_ space: Space) {
        guard let space = spaces.first(where: { $0.id == space.id && $0.workspace == true }) else { return }
        if needsSpaceDeleteConfirmation(space) {
            SpaceTray.confirmDelete(space, browser: self)
        } else {
            deleteSpace(space.id, undoable: true)
        }
    }

    /// A deletion drops this row in every window. The saved page list
    /// omits terminals, including shells parked in another window.
    func needsSpaceDeleteConfirmation(_ space: Space) -> Bool {
        let id = space.id
        if space.ownSignIns || !pages(in: id).isEmpty { return true }
        let windows = [self] + BrowserWindows.shared.normalBrowsers.filter { $0 !== self }
        return windows.contains { browser in
            let row = browser.spaceID == id ? browser.tabs : browser.parked[id]?.tabs ?? []
            return row.contains { (space.workspace == true && !$0.isBlank) || $0.holdsTerminal }
        }
    }

    func terminalTabs(in id: UUID) -> [Tab] {
        id == spaceID ? tabs.filter { !travels($0) } : parked[id]?.tabs ?? []
    }

    /// The tab of a page whose agent says most (TerminalSpace.rank), nil
    /// while none says anything.
    func loudest(in id: UUID) -> Tab? {
        #if PHANTOM_RUST
        return PhantomTerminals.loudest(terminalTabs(in: id))
        #else
        return terminalTabs(in: id).filter { $0.terminal?.pose != nil }
            .min { TerminalSpace.rank($0.terminal?.pose) < TerminalSpace.rank($1.terminal?.pose) }
        #endif
    }

    /// How many of Terminal's pages have an agent asking for you: the count
    /// on its mark in the foot.
    var terminalAsks: Int {
        #if PHANTOM_RUST
        var states: [UInt8] = []
        func append(_ id: UUID) {
            let active = spaceID == id
            let row = active ? tabs : parked[id]?.tabs ?? []
            for tab in row where !active || !travels(tab) {
                if let pose = tab.terminal?.pose {
                    states.append(PhantomTerminals.State(pose: pose).rawValue)
                }
            }
            states.append(.max)
        }
        append(Space.terminalID)
        if TerminalSpace.on {
            for space in spaces where space.workspace == true { append(space.id) }
        }
        return phantom_workspace_asks(states, states.count)
        #else
        ([Space.terminalID] + workspaces.map(\.id)).filter { loudest(in: $0)?.terminal?.pose == .hand }.count
        #endif
    }

    /// How many rows stand over a page of Terminal's own rows: its word,
    /// and under it a workspace's name or, on Terminal's page, the folder
    /// its workspaces stand in and a row each while it is open: no folder
    /// while there is no workspace. None for any other space.
    func terminalHead(_ id: UUID) -> Int {
        guard inTerminal(id) else { return 0 }
        guard id == Space.terminalID else { return 2 }
        return workspaces.isEmpty ? 1 : workspacesShut ? 2 : 2 + workspaces.count
    }

    /// Terminal in a window of its own, for another screen: a new window
    /// on the page of Terminal's you were on, or its own, with every
    /// terminal of this window's, and this one back among your tabs.
    func popOutTerminal() {
        guard TerminalSpace.on, windowPurpose == .normal, !blank else { return }
        let page = inTerminal ? spaceID : Space.terminalID
        if inTerminal, let home = turnOrder.first(where: { !$0.isTerminal }) { switchSpace(to: home.id) }
        let window = BrowserWindows.shared.newWindow(from: self)
        sendTerminals(to: window)
        window.switchSpace(to: page)
    }

    /// Every terminal of Terminal's pages out of this window into `other`,
    /// the same tabs as they run, each on the page it was on. Web tabs
    /// stay: windows have their own rule for those (KeptEverywhere.swift).
    func sendTerminals(to other: Browser) {
        guard TerminalSpace.on, other !== self, windowPurpose == .normal, other.windowPurpose == .normal, !other.blank else { return }
        for id in [Space.terminalID] + workspaces.map(\.id) {
            let here = id == spaceID
            let front = here ? activeID : parked[id]?.active
            let source = here ? tabs : parked[id]?.tabs ?? []
            let links = here ? pairs : parked[id]?.pairs ?? []
            #if PHANTOM_RUST
            let (moving, staying, kept, split, focus) = PhantomTerminals.transfer(
                source, pairs: links, active: front, parked: id != other.spaceID, travels: { travels($0) })
            #else
            let moving = source.filter {
                TerminalPage.isTerminal($0.pending ?? $0.address) && !$0.shy && !travels($0)
            }
            let ids = Set(moving.map(\.id))
            // Two side by side (Split.swift) stay so only where both go to
            // a row out of sight; anywhere else they go as two, still running.
            let split = links.filter { ids.contains($0.first) && ids.contains($0.second) }
            let kept = links.filter { !ids.contains($0.first) && !ids.contains($0.second) }
            let staying = source.filter { !ids.contains($0.id) }
            let focus = front.map { ids.contains($0) } ?? false
            #endif
            guard !moving.isEmpty else { continue }
            if here {
                pairs = kept
                moving.forEach { moveOut($0) }
            } else {
                for tab in moving {
                    if let page = tab.builtPage, let stage = page.superview as? StageView { stage.relinquish(page) }
                    tab.builtPage?.removeFromSuperview()
                }
                parked[id]?.tabs = staying
                parked[id]?.pairs = kept
                if focus { parked[id]?.active = nil }
            }
            if id == other.spaceID {
                moving.forEach { other.moveIn($0, selecting: false) }
            } else {
                moving.forEach { other.prepare($0) }
                var row = other.parked[id] ?? other.loadRow(id)
                row.tabs += moving
                row.pairs += split
                if focus { row.active = front }
                other.parked[id] = row
            }
        }
    }

    /// Whether a gesture's fingers are on the word Terminal, or over it:
    /// the address and the lights too, which are on top of every page.
    func onTerminalWord(_ event: NSEvent) -> Bool {
        guard inTerminal, let pages = ColumnPages.of(self), event.window === pages.window else { return false }
        let y = pages.convert(event.locationInWindow, from: nil).y
        return y < TerminalWord.top(self) + SideBar.row + SideBar.gap / 2
    }
}

// MARK: - the word

/// The word Terminal over its pages, a space's name's line: a click goes to
/// Terminal's own page. At its end a mark for each workspace, its state,
/// the one on screen on a plate: a click goes there. Dragged along the
/// marks, a workspace takes another place, as a space does in the foot
/// (SpaceRow): the pages a swipe goes through follow.
struct TerminalWord: View {
    let browser: Browser
    @Environment(\.tone) private var tone
    @Environment(\.tabTitleSize) private var titleSize
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var hovering = false
    /// The workspace in the hand, and how far it has come.
    @State private var lifted: UUID?
    @State private var lift: CGFloat = 0
    /// While a drag is on. The column takes its cells out and back in a
    /// moment after a change of page, which breaks a drag off with no end
    /// to it: the mark in the hand goes back then, not left where it was.
    @GestureState private var dragging = false

    /// Where the word's line starts, down from the column's top: under the
    /// pins, where a space's name is.
    @MainActor static func top(_ browser: Browser) -> CGFloat {
        ColumnLayout.pinsTop(browser) + ColumnLayout.pinBlock(count: browser.gridPins.count, width: browser.prefs.sideWidth)
    }

    var body: some View {
        let home = browser.spaceID == Space.terminalID
        let spaces = browser.workspaces
        HStack(spacing: SideBar.markGap) {
            Image(systemName: TerminalSpace.icon)
                .font(.system(size: 11.5, weight: .medium))
                .frame(width: SideBar.mark, height: SideBar.mark)
            Text("Terminal").lineLimit(1).fixedSize().layoutPriority(1)
            Spacer(minLength: 4)
            // Marks while they have room beside the word; past it, dots.
            ViewThatFits(in: .horizontal) {
                marks(spaces, small: false)
                marks(spaces, small: true)
            }
            .animation(still ? nil : .spring(response: 0.36, dampingFraction: 0.6), value: spaces.map(\.id))
            .onChange(of: dragging) { _, on in
                if !on, lifted != nil {
                    lifted = nil
                    lift = 0
                }
            }
        }
        .font(.system(size: titleSize, weight: .semibold))
        .foregroundStyle(home ? Palette.strong(on: tone) : Palette.muted(on: tone))
        .padding(.leading, SideBar.inner)
        .padding(.trailing, 4) // design: Align the title with tab labels and the marks with row actions.
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: SideBar.row)
        .background { if hovering && !home { SelectionPlate(corner: SideBar.radius, state: .hover) } }
        .contentShape(RoundedRectangle(cornerRadius: SideBar.radius, style: .continuous))
        .onHover { hovering = $0 }
        .onTapGesture { if !home { browser.switchSpace(to: Space.terminalID) } }
        .steadyMenu(actions: true) { TerminalMenu(browser: browser, space: browser.spaces.first(where: \.isTerminal) ?? .terminal) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Terminal")
        .accessibilityAddTraits(.isHeader)
    }

    private func marks(_ spaces: [Space], small: Bool) -> some View {
        // A mark and the room to the next.
        let pitch: CGFloat = small ? 10 : 23
        #if PHANTOM_RUST
        // Locate the lifted mark once for the row, including the alternate
        // compact rendering, and reuse the same shift for layout and motion.
        let from = lifted.flatMap { id in spaces.firstIndex { $0.id == id } }
        let plan = from.map { phantom_workspace_drag(spaces.count, $0, Double(lift), Double(pitch)) }
        #endif
        return HStack(spacing: small ? 0 : 1) {
            ForEach(Array(spaces.enumerated()), id: \.element.id) { index, space in
                #if PHANTOM_RUST
                let distance = shift(index, from: from, plan: plan)
                #else
                let distance = shift(index, spaces, pitch)
                #endif
                WorkspaceMark(browser: browser, space: space, on: space.id == browser.spaceID, small: small)
                    .transition(.scale(scale: 0.4).combined(with: .opacity))
                    .offset(x: distance)
                    .zIndex(lifted == space.id ? 1 : 0)
                    .animation(lifted == nil || lifted == space.id ? nil : Motion.settle, value: distance)
                    .highPriorityGesture(drag(space, spaces, pitch))
            }
        }
    }

    #if PHANTOM_RUST
    private func landing(_ from: Int, _ count: Int, _ pitch: CGFloat) -> Int {
        phantom_workspace_drag(count, from, Double(lift), Double(pitch)).slot
    }

    private func shift(_ index: Int, from: Int?, plan: PhantomWorkspaceDrag?) -> CGFloat {
        guard let plan else { return 0 }
        if index == from { return lift }
        return (plan.first..<plan.end).contains(index) ? CGFloat(plan.shift) : 0
    }
    #else
    /// Where the workspace in the hand would land among the marks.
    private func landing(_ from: Int, _ count: Int, _ pitch: CGFloat) -> Int {
        min(max(from + Int((lift / pitch).rounded()), 0), count - 1)
    }

    /// Each mark's way out of the one in the hand's path.
    private func shift(_ index: Int, _ spaces: [Space], _ pitch: CGFloat) -> CGFloat {
        guard let lifted, let from = spaces.firstIndex(where: { $0.id == lifted }) else { return 0 }
        if index == from { return lift }
        let to = landing(from, spaces.count, pitch)
        if from < to, index > from, index <= to { return -pitch }
        if from > to, index < from, index >= to { return pitch }
        return 0
    }

    #endif
    private func drag(_ space: Space, _ spaces: [Space], _ pitch: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 4)
            .updating($dragging) { _, on, _ in on = true }
            .onChanged { drag in
                lifted = space.id
                lift = drag.translation.width
            }
            .onEnded { _ in
                guard lifted == space.id, let from = spaces.firstIndex(where: { $0.id == space.id }) else { return }
                let to = landing(from, spaces.count, pitch)
                var plain = Transaction()
                plain.disablesAnimations = true
                withTransaction(plain) {
                    browser.moveWorkspace(space.id, to: to)
                    lifted = nil
                    lift = 0
                }
            }
    }
}

/// A workspace's state as a mark: the face of the agent in it that says
/// most, a dot while none says anything.
struct WorkspaceState: View {
    let leader: Tab?
    var on = false
    var size: CGFloat = 13
    @Environment(\.tone) private var tone

    var body: some View {
        if let tab = leader {
            AgentFace(tab: tab, size: size, tint: on || tab.terminal?.pose == .hand ? Palette.strong(on: tone) : Palette.muted(on: tone), tip: false)
        } else {
            Circle()
                .fill(on ? Palette.strong(on: tone) : Palette.ink.opacity(SpaceSlot.dim))
                .frame(width: on ? 6 : 4, height: on ? 6 : 4)
        }
    }
}

struct WorkspaceMark: View {
    let browser: Browser
    let space: Space
    let on: Bool
    var small = false
    @Environment(\.tone) private var tone
    @State private var hovering = false

    var body: some View {
        let leader = browser.loudest(in: space.id)
        Button { browser.switchSpace(to: space.id) } label: {
            ZStack {
                if !small {
                    RoundedRectangle(cornerRadius: 7, style: .continuous) // design: Keep the 22-point workspace mark inside the sidebar selection curve.
                        .fill(on ? Palette.wash(on: tone) : hovering ? Palette.hover(on: tone) : .clear)
                }
                if small {
                    Circle()
                        .fill(on || leader?.terminal?.pose == .hand ? Palette.strong(on: tone) : Palette.ink.opacity(SpaceSlot.dim))
                        .frame(width: on ? 6 : 4, height: on ? 6 : 4)
                } else {
                    WorkspaceState(leader: leader, on: on)
                }
            }
            .frame(width: small ? 10 : 22, height: 22)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(false)
        .onHover { hovering = $0 }
        .keyTip(space.name, side: .below)
        .steadyMenu(actions: true) { TerminalMenu(browser: browser, space: space) }
        .accessibilityLabel(space.name)
        .accessibilityValue([TerminalSpace.said(leader?.terminal?.pose), on ? "On screen" : ""].filter { !$0.isEmpty }.joined(separator: ", "))
    }
}

/// The folder Terminal's workspaces stand in on its own page, drawn as a
/// folder of yours is (NestRow): a click folds them away, and the plus at
/// its end, under the pointer, makes one.
struct WorkspacesHead: View {
    let browser: Browser
    @Environment(\.tone) private var tone
    @Environment(\.tabTitleSize) private var titleSize
    @State private var hovering = false

    var body: some View {
        let ink = Palette.strong(on: tone)
        HStack(spacing: SideBar.markGap) {
            Face(pose: .seen, size: SideBar.folder, tint: ink, folder: true, unfolded: !browser.workspacesShut, weight: SideBar.folderWeight)
                .frame(width: SideBar.mark, height: SideBar.mark)
            Text("Workspaces").lineLimit(1)
                .font(.system(size: titleSize, weight: .medium))
                .foregroundStyle(ink)
            Spacer(minLength: 4)
            if hovering {
                Button { browser.addWorkspace() } label: {
                    Image(systemName: "plus")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(Palette.muted(on: tone))
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .focusable(false)
                .keyTip("New Workspace", side: .below)
                .accessibilityLabel("New Workspace")
            }
        }
        .padding(.leading, 10)
        .padding(.trailing, 4) // design: Align the heading with labels and the plus button with row actions.
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: SideBar.row)
        .background { if hovering { SelectionPlate(corner: SideBar.radius, state: .hover) } }
        .contentShape(RoundedRectangle(cornerRadius: SideBar.radius, style: .continuous))
        .onHover { hovering = $0 }
        .onTapGesture { browser.workspacesShut.toggle() }
        .steadyMenu(actions: true) { TerminalMenu(browser: browser, space: browser.spaces.first(where: \.isTerminal) ?? .terminal) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Workspaces")
        .accessibilityValue(browser.workspacesShut ? "Closed" : "Open")
        .accessibilityAddTraits(.isButton)
    }
}

/// A workspace on Terminal's own page: its state, its name, and what its
/// agent says. A click goes there.
struct WorkspaceRow: View {
    let browser: Browser
    let space: Space
    @Environment(\.tone) private var tone
    @Environment(\.tabTitleSize) private var titleSize
    @State private var hovering = false
    @ObservedObject private var drop = SpaceDrop.shared

    var body: some View {
        let leader = browser.loudest(in: space.id)
        let pose = leader?.terminal?.pose
        // A tab in the hand over it, as over a space in the foot (SpaceDrop).
        let held = drop.slot == space.id
        Button { browser.switchSpace(to: space.id) } label: {
            HStack(spacing: SideBar.markGap) {
                WorkspaceState(leader: leader, on: pose == .hand)
                    .frame(width: SideBar.mark, height: SideBar.mark)
                Text(space.name).lineLimit(1)
                    .foregroundStyle(TerminalSpace.unnamed(space.name) ? Palette.muted(on: tone) : Palette.strong(on: tone))
                Spacer(minLength: 4)
                Text(TerminalSpace.said(pose)).lineLimit(1)
                    .fixedSize().layoutPriority(1)
                    .font(.system(size: max(10, titleSize - 2)))
                    .foregroundStyle(pose == .hand ? Palette.strong(on: tone) : Palette.muted(on: tone))
            }
            .font(.system(size: titleSize))
            .padding(.leading, SideBar.inner)
            .padding(.trailing, SideBar.inner)
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: SideBar.row)
            .background { if hovering || held { SelectionPlate(corner: SideBar.radius, state: .hover) } }
            .overlay {
                if held { RoundedRectangle(cornerRadius: SideBar.radius, style: .continuous).strokeBorder(Color.accentColor, lineWidth: 2) }
            }
            .contentShape(RoundedRectangle(cornerRadius: SideBar.radius, style: .continuous))
        }
        .buttonStyle(.plain)
        .focusable(false)
        .background(SpaceAnchor(kind: .slot(space.id)))
        .onHover { hovering = $0 }
        .steadyMenu(actions: true) { TerminalMenu(browser: browser, space: space) }
        .accessibilityLabel(space.name)
        .accessibilityValue(TerminalSpace.said(pose))
    }
}

/// What Terminal's word, a workspace's mark, row or name offer: none of a
/// space's own lines (its icon, its look, its sign-ins) are theirs.
struct TerminalMenu: View {
    let browser: Browser
    let space: Space

    var body: some View {
        if space.workspace == true {
            Button("Rename Workspace\u{2026}", mark: "pencil") {
                SpaceAsk.name(space, browser: browser) { browser.renameSpace(space.id, to: $0) }
            }
            if space.id == browser.spaceID, SpaceTray.shown == nil {
                Divider()
                KeptFolderItems(browser: browser)
            }
            Divider()
            Button("New Workspace", mark: "plus") { browser.addWorkspace() }
            Button("Open Terminal in New Window", mark: "macwindow.badge.plus") { browser.popOutTerminal() }
            Divider()
            Button("Close Workspace", mark: "xmark", role: .destructive) { browser.closeWorkspace(space) }
        } else {
            Button("New Workspace", mark: "plus") { browser.addWorkspace() }
            Button("Open Terminal in New Window", mark: "macwindow.badge.plus") { browser.popOutTerminal() }
            if space.id == browser.spaceID, SpaceTray.shown == nil {
                Divider()
                KeptFolderItems(browser: browser)
            }
        }
    }
}

// MARK: - the pull that makes a workspace

/// The disc a pull past Terminal's last page shows, the one a page's swipe
/// back has (PullView), a plus in its arrow's place. A view of the column's
/// own, over everything in it: the pager's pictured row covers the column's
/// SwiftUI, and masks it, whenever the pages go as pictures.
@MainActor
enum TerminalPull {
    static func show(_ pull: Pull?, in browser: Browser) {
        guard let column = browser.column else { return }
        let have = column.subviews.lazy.compactMap { $0 as? PullView }.first
        guard let view = have ?? (pull == nil ? nil : PullView()) else { return }
        view.art = "plus"
        if pull != nil {
            let band = column.spaceBand(browser) ?? column.bounds
            let frame = CGRect(x: band.minX, y: 0, width: band.width, height: column.bounds.height)
            if view.frame != frame { view.frame = frame }
            if column.subviews.last !== view { column.addSubview(view, positioned: .above, relativeTo: nil) }
        }
        view.show(pull)
    }
}
