import AppKit
import SwiftTerm
#if PHANTOM_RUST
import PhantomTabs
#endif
import SwiftUI

// yab://terminal: a tab that is a shell. As with mail (MailPage), the page is
// only a ground and the app draws over it, here the terminal (PageTerminal in
// PageContent). Any tab at this address, in any space, has a shell of its
// own: the space is the task, and its terminals stand among its pages.

enum TerminalPage {
    static let url = URL(string: "yab://terminal")!
    static let host = "terminal"

    static func isTerminal(_ url: URL?) -> Bool {
        url?.scheme == DiaryPage.scheme && url?.host() == host
    }

    static var page: Data { Data(html.utf8) }

    static let html = #"""
    <!doctype html><html><head><meta charset="utf-8"><title>Terminal</title>
    <style>html,body{margin:0;height:100%;background:#fff}@media (prefers-color-scheme: dark){html,body{background:#1c1c1c}}</style>
    </head><body></body></html>
    """#
}

/// A terminal tab's shell and the view that draws it. Made when the tab is
/// first shown and found again each time you come back to it. What its row
/// says comes from here: the folder at rest, the program while one runs, and
/// an agent's own word on how it is doing (OSC 7501, which Claude Code and
/// Codex send to a terminal that answers their question about it).
@MainActor
@Observable
final class TerminalSession: LocalProcessTerminalViewDelegate {
    @ObservationIgnored let view = LocalProcessTerminalView(frame: NSRect(x: 0, y: 0, width: 800, height: 500))
    @ObservationIgnored private weak var tab: Tab?

    /// Where the shell is.
    private(set) var folder = FileManager.default.homeDirectoryForCurrentUser.path
    /// The program in front of the shell, as it was started; nil at the prompt.
    private(set) var command: String?
    /// The foreground coding agent, by its CLI name.
    private(set) var agent: String?
    /// The title the program in front gave its window.
    private(set) var said: String?
    /// What the program says of itself: at work, asking, done.
    private(set) var status: TerminalProgramStatus?
    /// It ended while you were elsewhere, and you haven't come to see.
    private(set) var unseen = false
    /// The process group in front, 0 for the shell itself, and the one that
    /// was when `said` came: a prompt's own title is not a program's.
    #if PHANTOM_RUST
    @ObservationIgnored private var watch = PhantomWatch()
    @ObservationIgnored private var closed = false
    @ObservationIgnored private var jobExit: TerminalJobExit?
    @ObservationIgnored private var display = PhantomTerminalDisplay()
    private var titleSource: PhantomTerminalDisplay.Source = .folder
    private var statusTitle: String?
    private(set) var statusMessage: String?
    #else
    @ObservationIgnored private var front: pid_t = 0
    @ObservationIgnored private var saidBy: pid_t = 0
    var statusMessage: String? { status?.message }
    #endif

    /// How each agent is started, and what its tab is called until it says.
    static let agents = ["claude": "Claude Code", "codex": "Codex", "gemini": "Gemini", "agy": "Antigravity"]

    static func of(_ tab: Tab) -> TerminalSession? {
        // An outgoing workspace can still mount its view during the
        // transition, after Tab.close has released the original session.
        guard !tab.gone else { return nil }
        if let have = tab.terminalSession { return have }
        let made = TerminalSession(tab)
        // Held by the tab, which lets go of it when it is closed (Tab.close):
        // the shell ends then, not while the tab is only put down or asleep.
        tab.terminalSession = made
        return made
    }

    private init(_ tab: Tab) {
        self.tab = tab
        view.processDelegate = self
        view.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
        // The page's own ground and ink (Palette), light and dark.
        view.nativeBackgroundColor = Palette.NS.ground
        view.nativeForegroundColor = Palette.NS.ink
        #if PHANTOM_RUST
        view.deferHiddenPresentation()
        if TerminalSpace.on, PhantomShellLaunch.eligible(tab) {
            let reader = PhantomPullReader { [weak self] group, link in
                self?.receivePull(group, link: link)
            }
            view.process.observePhantomOutput { bytes, fd in reader.feed(bytes, fd: fd) }
        }
        #endif
        // A test world's window is often behind others, and its pictures
        // are taken there: drawn all the same.
        if Store.testing { view.suspendsRenderingWhenNotVisible = false }
        let shell = ProcessInfo.processInfo.environment["SHELL"] ?? "/bin/zsh"
        // A login shell, so PATH is the person's own and claude, codex, agy
        // and gemini are found as they are in any other terminal.
        let environment = Terminal.getEnvironmentVariables(termName: "xterm-256color")
        #if PHANTOM_RUST
        if let helper = PhantomShellLaunch.helperPath, PhantomShellLaunch.eligible(tab) {
            let size = view.getWindowSize()
            let launch = PhantomShellLaunch(key: PhantomShellLaunch.key(tab.id), helper: helper, shell: shell,
                                           home: folder, environment: environment,
                                           rows: max(1, size.ws_row), columns: max(1, size.ws_col))
            view.process.awaitPhantomShell()
            // File and process work never waits on the main thread. Keep this
            // session until the handshake ends so a racing close can stop it.
            Task {
                let connection = await Task.detached(priority: .userInitiated) { launch.connect() }.value
                if connection.pid > 0 {
                    view.process.attachPhantomShell(pid: connection.pid, master: connection.master,
                                                      output: connection.output, replay: connection.replay)
                    if closed { view.process.endPhantomShell() }
                    else { returnedToWindow() }
                } else if !closed {
                    startLocal(shell, environment: environment)
                    view.process.flushPhantomInput()
                }
            }
            Self.monitor.insert(self)
            return
        }
        #endif
        startLocal(shell, environment: environment)
        if Store.phantom {
            Self.monitor.insert(self)
            return
        }
        Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] timer in
            MainActor.assumeIsolated {
                guard let self else { timer.invalidate(); return }
                self.look()
            }
        }
    }

    private func startLocal(_ shell: String, environment: [String]) {
        view.startProcess(executable: shell, environment: environment,
                          execName: "-" + (shell as NSString).lastPathComponent, currentDirectory: folder)
    }

    #if PHANTOM_RUST
    private func receivePull(_ group: pid_t, link: String) {
        guard !closed, let tab, tab.terminalSession === self, !tab.gone,
              let browser = tab.delegate as? Browser else { return }
        // A link can precede the first title or clock tick. Never attribute a
        // queued event to a new job that has since taken over this terminal.
        look()
        guard watch.group == group, agent != nil, let url = URL(string: link) else { return }
        browser.keepTerminalPull(url, from: tab)
    }

    func closeShell() {
        closed = true
        view.process.endPhantomShell()
    }

    private static let monitor = TerminalMonitor<TerminalSession>(delay: { session, now in
        phantom_watch_delay(&session.watch, now, session.view.window == nil, session.jobExit != nil)
    }) { $0.look(periodic: true) }

    func returnedToWindow() {
        Self.monitor.wakeSoon()
        look(periodic: true)
    }
    #else
    private static let monitor = TerminalMonitor<TerminalSession> { $0.look(periodic: true) }
    #endif

    deinit {
        let view = view
        DispatchQueue.main.async { view.terminate() }
    }

    // MARK: - what the row says

    /// The row's name: the program's own title, else how it was started,
    /// and the folder at the prompt.
    var title: String {
        #if PHANTOM_RUST
        switch titleSource {
        case .report: return statusTitle ?? ""
        case .window: return said ?? ""
        case .agent: return agent.flatMap { Self.agents[$0] } ?? command ?? ""
        case .command: return command ?? ""
        case .folder: return folder == NSHomeDirectory() ? "~" : (folder as NSString).lastPathComponent
        }
        #else
        let here = folder == NSHomeDirectory() ? "~" : (folder as NSString).lastPathComponent
        guard let command else { return here }
        let own = Self.plain(status?.title ?? (saidBy == front ? said : nil) ?? "")
        if !own.isEmpty { return own }
        return agent.flatMap { Self.agents[$0] } ?? (command.isEmpty ? here : command)
        #endif
    }

    /// The folder, as the address plate says it.
    var place: String { (folder as NSString).abbreviatingWithTildeInPath }

    /// The agent's own mark in the prompt's place, while one is in front.
    var icon: NSImage? { agent.flatMap { AgentIcons.bundled($0 == "agy" ? "gemini" : $0) } }

    #if PHANTOM_RUST
    // Observe each visible value independently. Token counts and changing
    // progress text should not redraw a steady face or loading ring.
    private(set) var running = false
    private(set) var pose: FacePose?
    #else
    /// A program that says nothing of itself is in front: the ring a
    /// loading page has.
    var running: Bool { command != nil && agent == nil && pose == nil }

    /// The face at the row's end, as the program in front says it is doing.
    /// One that left without a word keeps no face: only an end stays.
    var pose: FacePose? {
        switch status?.state {
        case .blocked: return command == nil ? nil : .hand
        case .working: return command == nil ? nil : .think
        case .done: return unseen ? .done : nil
        case .error: return unseen ? .stuck : nil
        default: return nil
        }
    }
    #endif

    /// A program's own words, fit to show outside the terminal: nothing
    /// invisible in them, and without the star or spinner an agent puts first.
    static func plain(_ text: String) -> String {
        #if PHANTOM_RUST
        return PhantomTerminals.cleanTitle(text)
        #else
        return plainInSwift(text)
        #endif
    }

    static func plainInSwift(_ text: String) -> String {
        let seen = text.unicodeScalars.filter { ![.format, .control].contains($0.properties.generalCategory) }
        return String(String.UnicodeScalarView(seen.drop { $0.properties.generalCategory == .otherSymbol || $0 == " " }))
    }

    // MARK: - what is in front

    #if PHANTOM_RUST
    private func refreshDisplay(assigning: Bool = false) {
        let next = display.update(group: watch.group, command: command, agent: agent != nil,
                                  said: said, assigning: assigning, report: statusTitle,
                                  status: status.map { PhantomTerminals.State($0.state) } ?? .absent,
                                  inFront: tab.map(AgentFeed.shared.inFront) ?? false)
        if next.title != titleSource { titleSource = next.title }
        if next.pose != pose { pose = next.pose }
        if next.running != running { running = next.running }
        if next.unseen != unseen { unseen = next.unseen }
    }
    #endif

    /// Title and status callbacks publish after sampling a possible process change.
    @discardableResult
    private func look(periodic: Bool = false, progress: Bool = false, checkUnseen: Bool = true) -> Bool {
        guard let process = view.process, process.running else { return false }
        let shell = process.shellPid
        #if PHANTOM_RUST
        let unresolved = command?.isEmpty == true
        let source: UInt8
        if periodic {
            source = view.window != nil ? 1 : (jobExit == nil ? 2 : 4)
        } else {
            source = progress ? 3 : 0
        }
        let plan = phantom_watch(&watch, shell, process.childfd, ProcessInfo.processInfo.systemUptime,
                                 source, unresolved, tcgetpgrp)
        let readDirectory = plan.directory
        #else
        let group = tcgetpgrp(process.childfd)
        let now = group > 0 && group != shell ? group : 0
        let readDirectory = !Store.phantom || Self.needsFolder(previous: front, current: now)
        #endif
        // A foreground child cannot change the parent shell's directory.
        // Sample on entry and return, not for every agent spinner update.
        if readDirectory, let here = sampledFolder(of: shell), here != folder { folder = here }
        #if PHANTOM_RUST
        if plan.command {
            jobExit = nil
            if plan.group > 0 {
                let group = plan.group
                jobExit = TerminalJobExit(group: group) { [weak self] in
                    guard let self, self.watch.group == group else { return }
                    self.jobExit = nil
                    Self.monitor.wakeSoon()
                    self.look()
                }
            }
            Self.monitor.wakeSoon()
            let next = plan.group == 0 ? nil : PhantomTerminals.program(Self.arguments(of: plan.group))
            if agent != next?.agent { agent = next?.agent }
            if command != next?.command { command = next?.command }
        }
        // A title or status callback publishes once, after its own changes.
        if checkUnseen && (plan.command || unseen) { refreshDisplay() }
        return plan.command
        #else
        if now != front {
            front = now
            let words = now == 0 ? [] : Self.words(of: now)
            let names = words.prefix(2).map { (($0 as NSString).lastPathComponent as NSString).deletingPathExtension.lowercased() }
            agent = Self.agents.keys.first(where: names.contains)
            command = now == 0 ? nil : words.map { ($0 as NSString).lastPathComponent }.joined(separator: " ")
        }
        if checkUnseen, unseen, tab.map(AgentFeed.shared.inFront) ?? false { unseen = false }
        return false
        #endif
    }

    static func needsFolder(previous: pid_t, current: pid_t) -> Bool {
        current == 0 || current != previous
    }

    /// A process's folder, as the system keeps it.
    private func sampledFolder(of pid: pid_t) -> String? {
        var info = proc_vnodepathinfo()
        guard proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, &info, Int32(MemoryLayout<proc_vnodepathinfo>.size)) > 0 else { return nil }
        #if PHANTOM_RUST
        return withUnsafeBytes(of: &info.pvi_cdir.vip_path) { PhantomTerminals.changedFolder($0, matching: folder) }
        #else
        return withUnsafeBytes(of: &info.pvi_cdir.vip_path) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        #endif
    }

    /// The words a process was started with (KERN_PROCARGS2: their count,
    /// the program's path, padding, then each word ended by a zero).
    private static func arguments(of pid: pid_t) -> [UInt8] {
        var name = [CTL_KERN, KERN_PROCARGS2, pid]
        var size = 0
        guard sysctl(&name, 3, nil, &size, nil, 0) == 0, size > 4 else { return [] }
        var bytes = [UInt8](repeating: 0, count: size)
        guard sysctl(&name, 3, &bytes, &size, nil, 0) == 0, size > 4, size <= bytes.count else { return [] }
        bytes.removeLast(bytes.count - size)
        return bytes
    }

    #if !PHANTOM_RUST
    private static func words(of pid: pid_t) -> [String] {
        let bytes = arguments(of: pid)
        guard bytes.count > 4 else { return [] }
        let count = bytes.withUnsafeBytes { Int($0.loadUnaligned(as: Int32.self)) }
        guard count > 0 else { return [] }
        let tail = bytes[4...].drop { $0 != 0 }.drop { $0 == 0 }
        let words = tail.split(separator: 0, maxSplits: count, omittingEmptySubsequences: false)
        guard words.count > count else { return [] }
        return words.prefix(count).map { String(decoding: $0, as: UTF8.self) }
    }
    #endif

    // MARK: - LocalProcessTerminalViewDelegate

    func sizeChanged(source: LocalProcessTerminalView, newCols: Int, newRows: Int) {}
    func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}

    func setTerminalTitle(source: LocalProcessTerminalView, title: String) {
        // Whose title it is: a program starts and names its window inside one second.
        #if PHANTOM_RUST
        let commandChanged = look(checkUnseen: false)
        let shown = PhantomTerminalDisplay.cleaned(title, matching: said)
        let changed = shown != said
        if changed { said = shown }
        if display.needsRefresh(group: watch.group, command: commandChanged, titleChanged: changed, assigning: true) {
            refreshDisplay(assigning: true)
        }
        #else
        look()
        // Kept as the row shows it, and only when that changes: an agent
        // turns a spinner in its title ten times a second, and every new
        // value here draws the row again.
        let shown = Self.plain(title)
        if shown != said { said = shown }
        saidBy = front
        #endif
    }

    func programStatusChanged(source: TerminalView, records: [TerminalProgramStatus]) {
        // Of several, the one that most needs you leads: asking, failed, at work, done.
        #if PHANTOM_RUST
        let lead = records.count <= 1 ? records.first :
            (source.leadingProgramStatus(in: records) ?? PhantomTerminals.lead(in: records))
        let progress = lead?.state == .working && status?.state == .working
            && lead?.id == status?.id && lead?.effectiveApp == status?.effectiveApp
            && lead?.title == status?.title
        let commandChanged = look(progress: progress, checkUnseen: false)
        var titleChanged = false
        if lead?.title != status?.title {
            let next = PhantomTerminalDisplay.cleaned(lead?.title, matching: statusTitle)
            if next != statusTitle {
                statusTitle = next
                titleChanged = true
            }
        }
        if lead?.message != statusMessage { statusMessage = lead?.message }
        #else
        look()
        let order: [TerminalProgramStatusState] = [.blocked, .error, .working, .done, .idle]
        let lead = records.min { order.firstIndex(of: $0.state) ?? 9 < order.firstIndex(of: $1.state) ?? 9 }
        if let state = lead?.state, state != status?.state, state == .done || state == .error {
            unseen = !(tab.map(AgentFeed.shared.inFront) ?? false)
        }
        #endif
        if lead != status { status = lead }
        #if PHANTOM_RUST
        let state = lead.map { PhantomTerminals.State($0.state) } ?? .absent
        if display.needsRefresh(group: watch.group, command: commandChanged, titleChanged: titleChanged, status: state) {
            refreshDisplay()
        }
        #endif
    }

    /// `exit`, or the shell gone some other way: the tab has nothing left to show.
    func processTerminated(source: TerminalView, exitCode: Int32?) {
        guard let tab else { return }
        #if PHANTOM_RUST
        guard !closed, tab.terminalSession === self, !BrowserWindows.shared.quitting else { return }
        #endif
        ExtensionDebugger.browser(of: tab)?.close(tab)
    }
}

extension TerminalSession {
    /// Every terminal tab, in every space of every window.
    static func tabs(from browser: Browser) -> [Tab] {
        let windows = BrowserWindows.shared.browsers
        return (windows.isEmpty ? [browser] : windows).flatMap(\.everyTab).filter { $0.terminal != nil }
    }

    /// That tab in front, wherever it stands: its window, then its space.
    static func show(_ tab: Tab, from browser: Browser) {
        let windows = BrowserWindows.shared.browsers
        guard let owner = (windows.isEmpty ? [browser] : windows).first(where: { $0.everyTab.contains { $0 === tab } }) else { return }
        if let space = owner.parked.first(where: { $0.value.tabs.contains { $0 === tab } })?.key {
            browser.goToParked(tab.id, in: space)
        } else {
            if owner !== browser { BrowserWindows.shared.window(for: owner)?.makeKeyAndOrderFront(nil) }
            owner.select(tab)
        }
    }
}

extension Tab {
    /// A sleeping terminal can still own a job behind the page.
    var holdsTerminal: Bool {
        terminalSession != nil || TerminalPage.isTerminal(pending ?? address)
    }

    /// The tab's terminal while it is on the terminal's page. Gone to another
    /// address, the shell stays behind it, and Back finds it as it was.
    var terminal: TerminalSession? {
        terminalSession.flatMap { TerminalPage.isTerminal(address) ? $0 : nil }
    }
}

/// The terminal in the page's place, on the terminal's own ground.
struct TerminalPane: View {
    let tab: Tab

    var body: some View {
        TerminalRoom(tab: tab)
            // A room of its own for each tab: one room kept the first tab's shell for all.
            .id(tab.id)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(Palette.ground)
    }
}

/// The session's one view moves into whichever room is showing the tab.
private struct TerminalRoom: NSViewRepresentable {
    let tab: Tab

    func makeNSView(context: Context) -> NSView {
        let room = NSView()
        guard let term = TerminalSession.of(tab)?.view else { return room }
        term.removeFromSuperview()
        // Pinned, not framed: the room has no size yet when SwiftUI makes it.
        term.translatesAutoresizingMaskIntoConstraints = false
        room.addSubview(term)
        NSLayoutConstraint.activate([
            term.leadingAnchor.constraint(equalTo: room.leadingAnchor),
            term.trailingAnchor.constraint(equalTo: room.trailingAnchor),
            term.topAnchor.constraint(equalTo: room.topAnchor),
            term.bottomAnchor.constraint(equalTo: room.bottomAnchor),
        ])
        // The keys go to the shell as soon as the tab shows.
        DispatchQueue.main.async { [weak tab] in
            guard let window = term.window else { return }
            window.makeFirstResponder(term)
            #if PHANTOM_RUST
            tab?.terminalSession?.returnedToWindow()
            #endif
        }
        return room
    }

    func updateNSView(_ room: NSView, context: Context) {}
}
