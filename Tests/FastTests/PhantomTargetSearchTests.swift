#if PHANTOM_RUST
import Testing
@testable import Fast

@MainActor
struct PhantomTargetSearchTests {
    private func target(_ id: String, _ title: String, _ aliases: [String] = [],
                        operation: Command = .moveToFolder) -> MenuCommandTarget {
        MenuCommandTarget(id: id, operation: operation, title: title, aliases: aliases) { _ in }
    }

    @Test func titleAndAliasScoresMatchNativeTargetsInSourceOrder() {
        let targets = [
            target("one", "Move Tab to Folder Work / Builds", ["move to builds", "pin to builds"]),
            target("two", "Rename Folder Builds…", operation: .renameFolder),
            target("three", "Move Tab to Terminal", ["move tab to space terminal"], operation: .moveToSpace),
            target("four", "Open Zürich", ["Start Zürich", "Z"]),
            target("five", "Open Cafe\u{301}"),
            target("six", "O’Brien’s Notes", ["open notes"]),
            target("seven", "Move Tab to Folder 😀 / Builds", ["move to builds"]),
            target("eight", "Open Alpha\0Beta")
        ]
        for text in ["mo", "pi bu", "builds pin", "MOVE  TO   Builds...", "rename folder builds",
                     "folder rename", "…", "ter", "tab space", "Move Tab to Terminal", "Z", "zür",
                     "open café", "o'brien's notes", "notes", "builds", "missing", "open", "beta"] {
            let expected = targets.enumerated().compactMap { index, target in
                target.score(text).map { (index, $0) }
            }
            let result = PhantomTargetSearch(targets, matching: text)
            #expect(result.hits.map(\.slot) == expected.map(\.0), "\(text)")
            #expect(result.hits.map(\.score) == expected.map(\.1), "\(text)")
            #expect(result.exact?.id == targets.first(where: { $0.matchesExactly(text) })?.id, "\(text)")
        }
    }

    @Test func destinationAndProjectKeepIndependentFirstMatches() {
        let targets = [
            target("folder", "Open Folder Research", ["Lisbon"]),
            target("project-a", "Lisbon Research", ["Open Project Lisbon Research"], operation: .openChatProject),
            target("project-b", "Lisbon", operation: .openChatProject)
        ]
        let result = PhantomTargetSearch(targets, matching: "lisbon")
        #expect(result.exact?.id == "folder")
        #expect(result.project?.id == "project-a")
        var rows: [(Suggestion, Double)] = []
        result.append(to: &rows)
        #expect(rows.compactMap { $0.0.menuTargetID } == ["folder", "project-a", "project-b"])
        #expect(rows.map(\.1) == [4, 3, 4])
    }

    @Test func eachQueryUsesOnlyCurrentlyEligibleTargets() {
        let destination = target("space", "Switch to Terminal", ["Go to Space Terminal"], operation: .switchSpace)
        #expect(PhantomTargetSearch([destination], matching: "go to space terminal").exact?.id == "space")
        let empty = PhantomTargetSearch([], matching: "go to space terminal")
        #expect(empty.hits.isEmpty && empty.exact == nil && empty.project == nil)
    }
}
#endif
