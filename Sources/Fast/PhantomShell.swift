#if PHANTOM_RUST
import CryptoKit
import Foundation
import PhantomTabs
import SwiftTerm

/// Endpoint names come only from local tab identity. A terminal URL, label,
/// shell command or working directory can never choose a different endpoint.
struct PhantomShellLaunch: Sendable {
    let key: String
    let helper: String
    let shell: String
    let home: String
    let environment: [String]
    let rows: UInt16
    let columns: UInt16

    static func key(_ id: UUID, profile: String = Store.name) -> String {
        let bytes = Data("phantom-pty-v1/\(profile)/\(id.uuidString)".utf8)
        return SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
    }

    static let helperPath: String? = {
        guard Store.phantom, let executable = Bundle.main.executableURL else { return nil }
        let path = executable.deletingLastPathComponent().appendingPathComponent("phantom-terminal").path
        return FileManager.default.isExecutableFile(atPath: path) ? path : nil
    }()

    @MainActor static func eligible(_ tab: Tab) -> Bool {
        !tab.shy && !tab.bench && tab.everywhere == nil
    }

    @MainActor static func reconnect(_ tab: Tab, url: URL) {
        guard url == TerminalPage.url, eligible(tab), helperPath != nil,
              phantom_shell_exists(key(tab.id)) else { return }
        // Resume badge and exit updates even for a sleeping split partner.
        _ = TerminalSession.of(tab)
    }

    @MainActor static func stopUnloaded(in space: UUID, window: UUID?) {
        guard helperPath != nil else { return }
        let entries = Session.read(space: space, window: window).tabs
        let ids = entries.compactMap { entry -> UUID? in
            guard entry.url == TerminalPage.url.absoluteString else { return nil }
            return entry.id.flatMap(UUID.init(uuidString:))
        }
        guard !ids.isEmpty else { return }
        DispatchQueue.global(qos: .utility).async {
            for id in ids { phantom_shell_stop(key(id)) }
        }
    }

    func connect() -> PhantomShell {
        let bytes = Array((environment.joined(separator: "\0") + "\0").utf8)
        return bytes.withUnsafeBufferPointer {
            phantom_shell_open(key, helper, shell, home, $0.baseAddress, $0.count, rows, columns)
        }
    }
}
#endif
