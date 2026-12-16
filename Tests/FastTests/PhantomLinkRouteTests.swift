#if PHANTOM_RUST
import Foundation
import Testing
@testable import Fast

@MainActor
struct PhantomLinkRouteTests {
    @Test func compiledOrderAgreesWithNativeMatching() throws {
        let rules = ["*.example.test/?q=build", "*.example.test?q=*", "example.test/work", "dev.example.test",
                     "docs.test", "*?q=[query]+*", "code.test/*/pull/*", "*alpha**beta*"]
            .map { LinkRoute(site: $0, space: UUID()) }
        let index = PhantomLinkRoutes(rules, manual: true, fallback: rules)
        let links = [
            "https://dev.example.test?q=build",
            "https://dev.example.test/?q=plan",
            "https://www.example.test/WORK%2Fplans",
            "https://example.test/workflow",
            "https://dev.example.test/alpha#beta",
            "https://notdocs.test/",
            "https://test/?q=%5Bquery%5D+answer",
            "https://code.test/org/pull/12",
            "https://code.test/alpha/beta",
            "https://code.test/caf%C3%A9/pull/12",
            "https://nam01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fdocs.test%2Fdocs"
        ]
        for text in links {
            let url = try #require(URL(string: text))
            #expect(index.best(for: url) == LinkRoutes.best(rules, for: url), "\(text)")
        }
    }

    @Test func changingRulesAndTheirOrderInvalidatesTheCompiledIndex() throws {
        let suite = "PhantomLinkRouteTests.\(UUID().uuidString)"
        let settings = try #require(UserDefaults(suiteName: suite))
        defer { settings.removePersistentDomain(forName: suite) }
        let routes = LinkRoutes(settings: settings)
        let host = "example.test", narrow = "example.test/work"
        let url = try #require(URL(string: "https://example.test/work/item"))
        routes.set(host, to: UUID())
        routes.set(narrow, to: UUID())
        routes.setMainWindow(narrow, enabled: true)
        #expect(routes.displayedRoutes.map(\.site) == [narrow, host])
        #expect(routes.opensInMain(for: url))
        routes.manualPriority = true
        #expect(!routes.opensInMain(for: url))
        routes.move(narrow, to: 0)
        #expect(routes.opensInMain(for: url))
        routes.setMainWindow(narrow, enabled: false)
        #expect(!routes.opensInMain(for: url))
        routes.setMainWindow(narrow, enabled: true)
        routes.replace(narrow, with: "example.test/other", to: UUID())
        #expect(!routes.opensInMain(for: url))
        routes.restore([LinkRoute(site: "*item*", space: UUID(), opensInMain: true)], defaultSpace: nil)
        #expect(routes.opensInMain(for: url))
        routes.remove("*item*")
        #expect(!routes.opensInMain(for: url))
    }

    @Test func canonicalUnicodeRulesRetainSwiftCharacterEquality() throws {
        let rules = [LinkRoute(site: "*cafe\u{301}*", space: UUID())]
        let index = PhantomLinkRoutes(rules, manual: true, fallback: rules)
        let url = try #require(URL(string: "https://example.test/caf%C3%A9"))
        #expect(index.best(for: url) == rules.first)
    }
}
#endif
