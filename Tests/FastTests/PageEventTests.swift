import JavaScriptCore
import Testing
import WebKit
@testable import Fast

@MainActor
struct PageEventTests {
    @Test func scrollChangesAndExplicitRefreshesSurviveCoalescing() throws {
        let js = try #require(JSContext())
        js.evaluateScript("""
        var events = {}, frames = [], log = [], height = 500;
        function listen(name, fn) { events[name] = fn; }
        var document = { hidden: false, addEventListener: listen, documentElement: {
          get scrollHeight() { if (document.hidden) throw Error('hidden layout'); return height; }
        }};
        var window = { innerHeight: 200, scrollY: 0, addEventListener: listen,
          webkit: { messageHandlers: { yabScroll: { postMessage(m) { log.push([m.y, m.max]); } } } } };
        var performance = { now() { return 200; } };
        function requestAnimationFrame(f) { frames.push(f); }
        function setTimeout(f) { f(); }
        function flush() { frames.splice(0).forEach(f => f()); }
        \(ScrollRelay.script)
        events.resize(); flush();
        events.scroll(); window.__yabReading(); flush();
        window.scrollY = 30; events.scroll(); flush();
        events.resize(); document.hidden = true; flush();
        height = 600; events.resize(); flush();
        document.hidden = false; events.visibilitychange(); flush();
        events.pageshow({persisted:true}); flush();
        """)
        #expect(js.exception == nil)
        let posted = js.evaluateScript("JSON.stringify(log)")?.toString()
        #expect(posted == "[[0,300],[0,300],[30,300],[30,400],[30,400]]")
    }

    private func page() async throws -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.inactiveSchedulingPolicy = .none
        let web = WKWebView(frame: CGRect(x: 0, y: 0, width: 640, height: 480), configuration: config)
        web.loadHTMLString("<!doctype html><title>Inbox</title><body></body>", baseURL: nil)
        for _ in 0..<100 {
            if (try? await web.evaluateJavaScript("document.title === 'Inbox' && !!document.body")) as? Bool == true {
                return web
            }
            try await Task.sleep(for: .milliseconds(25))
        }
        throw CocoaError(.fileReadUnknown)
    }

    @Test func walletCountsGroupsWithoutDescribingEveryOptionOnFocus() async throws {
        let web = try await page()
        let result = try await web.callAsyncJavaScript("""
        const replies = [];
        const relay = {postMessage(m) { if (m.kind === 'focus') replies.push(m.group); }};
        Object.defineProperty(window, 'webkit', {value:{messageHandlers:{yabWallet:relay}}});
        document.body.innerHTML = '<form><input id=a><input type=radio name=r><input type=radio name=r>' +
          '<input type=checkbox><input autocomplete=one-time-code></form>' +
          '<form><input id=b><input><input><select><option>Choice</option></select></form>';
        \(WalletRelay.script)
        const menu = document.querySelector('select');
        const options = menu.options;
        let read = false;
        Object.defineProperty(menu, 'options', {get() { read = true; return options; }});
        document.querySelector('#a').focus();
        if (replies.length) return false;
        document.querySelector('#b').focus();
        if (read || replies[0] !== 'form') return false;
        const description = window.__yabForm.describe();
        return description.length === 4 && description[3].options[0] === 'Choice' && read;
        """, contentWorld: .page)
        #expect(result as? Bool == true)
    }

    @Test func styleEditsSkipIconLookupsAndSameURLRewritesRevokeProof() async throws {
        let web = try await page()
        let result = try await web.callAsyncJavaScript("""
        const messages = [], timers = [];
        const webkit = {messageHandlers:{yabIcon:{postMessage(m) { messages.push(m); }}}};
        const window = {webkit};
        function setTimeout(f) { timers.push(f); return timers.length; }
        const icon = document.createElement('link');
        icon.rel = 'shortcut ICON'; icon.href = 'data:,old'; document.head.append(icon);
        \(IconRelay.script)
        const original = document.querySelectorAll;
        let queried = false;
        document.querySelectorAll = function(s) { queried = true; return original.call(this, s); };
        const style = document.createElement('style');
        document.head.append(style); style.textContent = 'body { color: blue }';
        await Promise.resolve();
        if (queried || timers.length || messages.length !== 2 || !window.__yabIconBorn[icon.href]) return false;
        icon.href = icon.href;
        await Promise.resolve();
        if (messages[2].icon === messages[0].icon) return false;
        document.title = 'Changed'; icon.href = 'data:,new';
        await Promise.resolve();
        if (messages[3].title !== 'Changed' || !messages[3].icon.includes('data:,new')) return false;
        icon.rel = 'alternate';
        await Promise.resolve();
        timers.forEach(f => f());
        return messages[1] === 0 && messages[4].icon.endsWith(':') && messages[5] === 1 && messages.length === 6;
        """, contentWorld: .page)
        #expect(result as? Bool == true)
    }
}
