#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomScriptSitesTests {
    private func script(_ name: String, _ rules: [String]) throws -> Userscript {
        try Userscript.read(UserscriptTests.script(["@name \(name)", "@namespace local"] + rules))
    }

    @Test func candidatesMatchNativeScopesInInstallOrder() throws {
        let scripts = try [
            script("Both", ["@match https://news.example.com/*", "@include https://news.*/*"]),
            script("All", []),
            script("Subdomains", ["@match *://*.example.com/*", "@exclude *://music.example.com/*"]),
            script("Written", ["@match https://example.tld/*"]),
            script("Regex", [#"@include /https?:\/\/app\.site\.test\/.*/"#]),
        ]
        let index = PhantomScriptSites(scripts.map(\.scopes))
        let hosts: [String?] = [nil, "", "news.example.com", "www.EXAMPLE.com", "notexample.com", "music.example.com",
                                "app.site.test", "example.co.uk", "news.local", "another.site"]
        for host in hosts {
            let expected = scripts.indices.filter { scripts[$0].mayRun(on: host) }
            #expect(index.candidates(on: host) == expected)
        }
        #expect(index.candidates(on: "bücher.test") == nil)
        let unicode = PhantomScriptSites([[.site("bücher.test")]])
        #expect(unicode.candidates(on: "example.com") == nil)
    }

    @Test func signInTrialAndReplacementUseCurrentLibrary() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let library = Userscripts(root: root)
        let work = UUID()
        let first = try script("First", ["@match *://*.example.com/*", "@grant none"])
        let second = try script("Second", ["@match *://*/*"])
        let profiles = AddonProfiles(signIn: work, enabled: true)
        try library.store(first, source: nil, enabled: true, profiles: profiles)
        try library.store(second, source: nil, enabled: true)
        let host = "news.example.com"
        let shared = library.scriptsForArming(on: host, signIn: nil, replacing: nil)
        #expect(shared.map(\.0) == [second.id])
        let original = library.scriptsForArming(on: host, signIn: work, replacing: nil)
        #expect(original.map(\.0) == [first.id])
        let again = library.scriptsForArming(on: host, signIn: work, replacing: nil)
        #expect(original.first?.2 === again.first?.2)
        #expect(library.scriptsForArming(on: host, signIn: work, replacing: first.id).isEmpty)
        let replacement = try script("First", ["@match https://other.test/*", "@grant GM_addStyle"])
        try library.store(replacement, source: nil, enabled: true, profiles: profiles)
        #expect(library.scriptsForArming(on: host, signIn: work, replacing: nil).isEmpty)
        let changed = library.scriptsForArming(on: "other.test", signIn: work, replacing: nil)
        #expect(changed.first?.0 == first.id && changed.first?.1 == false)
        #expect(changed.first?.2 !== original.first?.2)
    }
}
#endif
