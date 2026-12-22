import AppKit
import WebKit
@MainActor final class Check: NSObject, WKNavigationDelegate {
    func webView(_ view: WKWebView, didFinish navigation: WKNavigation!) {
        Task { @MainActor in
            do {
                let result = try await view.callAsyncJavaScript("""
                const section = document.getElementById('settings');
                const root = document.scrollingElement;
                const tests = [];
                const cases = [
                  ['connections', 'nuvio-copy-result', 'nuvio-pairing'],
                  ['connections', 'stremio-copy-result', 'stremio-pairing'],
                  ['advanced', 'discord-test-result', null],
                  ['log', 'diagnostics-result', null]
                ];
                for (const language of ['en','es','fr']) {
                  applyUiLanguage(language);
                  if (document.documentElement.lang !== language) throw new Error('locale did not update');
                  for (const palette of ['light','dark']) {
                    for (const glass of ['false','true']) {
                      for (const [tab, id, pairing] of cases) {
                        navigate(tab === 'log' ? 'log' : 'settings', tab);
                        document.documentElement.dataset.palette = palette;
                        document.documentElement.dataset.glass = glass;
                        if (tab === 'advanced') document.getElementById('discord-preview').open = true;
                        if (pairing) {
                          if (id.startsWith('stremio')) document.getElementById('stremio-setup').hidden = false;
                          document.getElementById(pairing).hidden = false;
                        }
                        const scroller = tab === 'log' ? document.getElementById('log-viewer') : section;
                        const status = document.getElementById(id);
                        const button = document.getElementById(status.dataset.button);
                        const geometry = () => [scroller.scrollHeight, document.getElementById('shell').getBoundingClientRect().height, button.getBoundingClientRect().height];
                        feedback(id);
                        const before = geometry();
                        if (getComputedStyle(status).position !== 'absolute') throw new Error(id+' reserves empty space');
                        feedback(id, 'Checking…', 'pending');
                        const pending = geometry();
                        feedback(id, 'Operation succeeded.', 'success');
                        const success = geometry();
                        feedback(id);
                        const cleared = geometry();
                        if (JSON.stringify(before) !== JSON.stringify(pending) || JSON.stringify(before) !== JSON.stringify(success) || JSON.stringify(before) !== JSON.stringify(cleared)) {
                          throw new Error(JSON.stringify({palette, glass, id, before, pending, success, cleared}));
                        }
                        feedback(id, 'A meaningful error message', 'error');
                        if (getComputedStyle(status).position !== 'static') throw new Error(id+' error hidden');
                        feedback(id);
                        window.scrollTo(0, 500);
                        if (root.scrollTop !== 0 || document.querySelector('footer').getBoundingClientRect().bottom > innerHeight) throw new Error(JSON.stringify({id,rootTop:root.scrollTop,footer:document.querySelector('footer').getBoundingClientRect().bottom,innerHeight,shell:document.getElementById('shell').getBoundingClientRect().height,section:scroller.getBoundingClientRect().height}));
                        tests.push(language+' '+palette+' '+glass+' '+id+' OK');
                      }
                    }
                  }
                }
                return tests.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(result ?? "")
                exit(0)
            } catch { print(error); exit(1) }
        }
    }
}
MainActor.assumeIsolated {
    let app = NSApplication.shared
    app.setActivationPolicy(.prohibited)
    let config = WKWebViewConfiguration()
    config.userContentController.addUserScript(WKUserScript(source: "window.__TAURI__={core:{invoke:(name)=>name==='app_version'?Promise.resolve('test'):Promise.resolve(false)}};", injectionTime: .atDocumentStart, forMainFrameOnly: true))
    let view = WKWebView(frame: NSRect(x: 0, y: 0, width: 360, height: 330), configuration: config)
    let check = Check()
    view.navigationDelegate = check
    let file = URL(fileURLWithPath: CommandLine.arguments[1])
    view.loadFileURL(file, allowingReadAccessTo: file.deletingLastPathComponent())
    DispatchQueue.main.asyncAfter(deadline: .now() + 15) { exit(2) }
    withExtendedLifetime((view, check)) { app.run() }
}
