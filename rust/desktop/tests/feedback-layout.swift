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
                for (const language of ['en','es','fr','vi']) {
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
                view.setFrameSize(NSSize(width: 360, height: 160))
                let home = try await view.callAsyncJavaScript("""
                navigate('home');
                const section = document.getElementById('home');
                const root = document.scrollingElement;
                const footer = document.querySelector('footer');
                const playing = document.getElementById('playing');
                const warning = document.getElementById('home-artwork-issue');
                document.getElementById('idle').hidden = true;
                playing.hidden = false;
                document.getElementById('title').textContent = 'Movie on Nuvio';
                document.getElementById('subtitle').textContent = 'Movie · Nuvio';
                document.getElementById('elapsed').textContent = '1:23';
                document.getElementById('duration').textContent = '2:15:00';
                const cases = [];
                for (const language of ['en','es','fr','vi']) {
                  applyUiLanguage(language);
                  for (const palette of ['light','dark']) {
                    document.documentElement.dataset.palette = palette;
                    warning.hidden = true;
                    const compactHeight = panelHeight();
                    warning.hidden = false;
                    warning.textContent = t('Add a TMDB credential in Settings for title, artwork and ratings.');
                    const desired = panelHeight();
                    if (desired <= compactHeight || desired <= innerHeight) throw new Error(JSON.stringify({language,palette,desired,compactHeight,innerHeight}));
                    if (section.scrollHeight <= section.clientHeight || footer.getBoundingClientRect().bottom > innerHeight + 1) throw new Error('Home has no usable scroll area or footer is clipped');
                    section.scrollTop = section.scrollHeight;
                    const progressBottom = document.querySelector('.progress').getBoundingClientRect().bottom;
                    if (section.scrollTop === 0 || progressBottom > section.getBoundingClientRect().bottom + 1 || root.scrollTop !== 0) throw new Error('Playback progress cannot be reached without moving the document');
                    section.scrollTop = 0;
                    cases.push(language+' '+palette+' capped Home OK');
                  }
                }
                return cases.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(home ?? "")
                view.setFrameSize(NSSize(width: 360, height: 330))
                let device = try await view.callAsyncJavaScript("""
                navigate('settings','connections');
                document.getElementById('trakt-form').hidden = false;
                const fixture = {user_code:'ABCD1234', verification_url:'https://auth.trakt.tv/activate',qr_size:21, qr_modules:Array(441).fill(true)};
                snapshot = {signing_in:true, trakt_device:fixture};
                const canvas = document.getElementById('trakt-device-qr');
                const prompt = document.getElementById('trakt-device-prompt');
                const results = [];
                for (const palette of ['light','dark']) {
                  document.documentElement.dataset.palette = palette;
                  renderTraktDevice();
                  if (prompt.hidden || canvas.width !== 116 || canvas.height !== 116 || document.getElementById('trakt-device-code').textContent !== 'ABCD1234') throw new Error('QR prompt is not visible');
                  const context = canvas.getContext('2d');
                  if (context.getImageData(0,0,1,1).data[0] !== 255 || context.getImageData(16,16,1,1).data[0] !== 0) throw new Error('QR quiet zone or modules are wrong');
                  const scroller = document.getElementById('settings');
                  scroller.scrollTop = 0;
                  document.getElementById('trakt-device-open').scrollIntoView({block:'end'});
                  if (document.getElementById('trakt-device-open').getBoundingClientRect().bottom > scroller.getBoundingClientRect().bottom + 1 || document.querySelector('footer').getBoundingClientRect().bottom > innerHeight + 1) throw new Error('QR activation control or footer clipped');
                  if (!document.getElementById('trakt-qr-sign-in').disabled || document.getElementById('trakt-browser-sign-in').disabled) throw new Error('Cannot switch authorization method');
                  results.push(palette+' QR prompt and scroll OK');
                }
                snapshot = {signing_in:false, trakt_device:null};
                renderTraktDevice();
                if (!prompt.hidden || document.getElementById('trakt-qr-sign-in').disabled) throw new Error('QR prompt not cleared after cancel');
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(device ?? "")
                let statuses = try await view.callAsyncJavaScript("""
                snapshot = {settings:{sharing:true, snooze:null,movie_id:'fixture',series_id:'fixture',trakt_client:''}, discord:'Connected',discord_issue:null, discord_retry_at:null, demo:false};
                navigate('settings','general');
                const cases = [['en','Connected','Signed updates are unavailable in this build.'],['es','Conectado','Las actualizaciones firmadas no están disponibles en esta versión.'],['fr','Connecté','Les mises à jour signées ne sont pas disponibles dans cette version.'],['vi','Đã kết nối','Bản dựng này không hỗ trợ cập nhật có chữ ký.']];
                const results = [];
                for (const [language,connected,update] of cases) {
                  applyUiLanguage(language);
                  renderDiscord();
                  text('update-message','Signed updates are unavailable in this build.');
                  if (document.getElementById('discord-connection-state').textContent !== 'Discord · '+connected) throw new Error('Discord status not localized: '+language);
                  if (document.getElementById('discord-status').title !== 'Discord · '+connected) throw new Error('Discord tooltip not localized: '+language);
                  if (document.getElementById('update-message').textContent !== update) throw new Error('Update message not localized: '+language);
                  results.push(language+' Discord status and signed update notice OK');
                }
                return results.join('\\n');
                """, arguments: [:], in: nil, contentWorld: .page)
                print(statuses ?? "")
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
