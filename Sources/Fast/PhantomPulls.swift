#if PHANTOM_RUST
import Darwin
import Foundation
import PhantomTabs

/// Owned by a single LocalProcess. All reads (including the synchronous
/// Rust callback) run under its session lock. Only complete links cross to
/// the main actor, never borrowed bytes, process arguments or the PTY.
final class PhantomPullReader: @unchecked Sendable {
    private let scanner = phantom_pulls_new()!
    private let receive: @MainActor @Sendable (pid_t, String) -> Void
    private var descriptor: Int32 = -1
    private var group: pid_t = 0
    private var seen = Set<String>()

    init(receive: @escaping @MainActor @Sendable (pid_t, String) -> Void) {
        self.receive = receive
    }

    deinit { phantom_pulls_free(scanner) }

    func feed(_ bytes: UnsafeBufferPointer<UInt8>, fd: Int32) {
        descriptor = fd
        defer { descriptor = -1 }
        phantom_pulls_feed(scanner, bytes.baseAddress, bytes.count, Unmanaged.passUnretained(self).toOpaque()) {
            context, link, count in
            guard let context, let link else { return }
            let reader = Unmanaged<PhantomPullReader>.fromOpaque(context).takeUnretainedValue()
            reader.found(UnsafeBufferPointer(start: link, count: count))
        }
    }

    private func found(_ bytes: UnsafeBufferPointer<UInt8>) {
        let job = tcgetpgrp(descriptor)
        guard job > 0 else { return }
        if job != group {
            group = job
            seen.removeAll(keepingCapacity: true)
        }
        // A full-screen agent can repaint one link hundreds of times. Also
        // bound how much one job can add from a long list of unrelated PRs.
        guard seen.count < 16 else { return }
        let link = String(decoding: bytes, as: UTF8.self)
        guard seen.insert(link.lowercased()).inserted else { return }
        DispatchQueue.main.async { [receive] in receive(job, link) }
    }
}

extension Browser {
    /// Put a sleeping, titled page above the divider of this terminal's own
    /// workspace. Never select a tab, switch spaces or navigate on output.
    func keepTerminalPull(_ url: URL, from source: Tab) {
        guard windowPurpose == .normal, !blank, !source.gone, PhantomShellLaunch.eligible(source),
              TerminalPage.isTerminal(source.pending ?? source.address),
              let holding = spaceHolding(source),
              url.scheme == "https", url.host == "github.com", url.user == nil, url.password == nil, url.port == nil,
              let key = LiveFolder.key(url) else { return }
        let target = source.homeSpace ?? holding
        guard inTerminal(target), var row = row(of: target) else { return }
        // Include a kept page's home when it is temporarily elsewhere.
        // Respect existing folders, split pairs and shared pins.
        let matches: (Tab) -> Bool = {
            LiveFolder.key($0.home) == key || LiveFolder.key($0.pending ?? $0.address) == key
        }
        if target != spaceID, tabs.contains(where: { $0.homeSpace == target && matches($0) }) { return }
        let page: Tab
        if let i = row.firstIndex(where: matches) {
            page = row[i]
            guard page.keepable, !page.kept, page.nest == nil, page.homeSpace == nil else { return }
            let splits = target == spaceID ? pairs : parked[target]?.pairs ?? []
            guard !splits.contains(where: { $0.first == page.id || $0.second == page.id }) else { return }
            row.remove(at: i)
        } else {
            let parts = url.path.split(separator: "/")
            page = Tab(later: Spaces.store(for: target))
            prepare(page)
            page.restore(url: url, title: "\(parts[0])/\(parts[1]) #\(parts[3])")
        }
        page.kept = true
        let end = row.lastIndex { $0.pin != nil || $0.kept }.map { $0 + 1 } ?? 0
        row.insert(page, at: end)
        if target == spaceID {
            lay(row)
            folderBook.refresh()
            writeSession()
        } else {
            parked[target]?.tabs = row
            // Include any tabs visiting the active space in their home row.
            if tabs.contains(where: { $0.homeSpace == target }) {
                writeSession()
            } else if let saved = parked[target] {
                writeRow(row, active: saved.active, space: target, pairs: saved.pairs)
            }
        }
    }
}
#endif
