import AppKit
import SwiftUI

@main
struct ReelSignalApp: App {
    @State private var presence: PresenceModel
    @State private var settingsWindow = ReelSignalSettingsWindow()

    init() {
        let model = PresenceModel()
        _presence = State(initialValue: model)
        model.restart()
    }

    var body: some Scene {
        MenuBarExtra("ReelSignal", systemImage: "play.tv") {
            Text(presence.status)
            Divider()
            if presence.isPaused {
                Button("Resume Sharing") { presence.resume() }
            } else if presence.isConnected {
                Button("Pause Sharing") { presence.pause() }
            }
            Menu("Test Discord") {
                Button("Movie") { presence.test(.movie) }
                Button("TV Episode") { presence.test(.episode) }
            }
            if presence.isTesting {
                Button("End Discord Test") { presence.restart() }
            }
            Button("Settings…") { settingsWindow.show(presence: presence) }
                .keyboardShortcut(",")
            Divider()
            Button("Quit ReelSignal") { presence.quit { NSApplication.shared.terminate(nil) } }
                .keyboardShortcut("q")
        }
        .menuBarExtraStyle(.menu)
    }
}
