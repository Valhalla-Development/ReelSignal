import AppKit
import SwiftUI

@main
struct ReelSignalApp: App {
    @State private var presence: PresenceModel
    @State private var showingSettings = false

    init() {
        let model = PresenceModel()
        _presence = State(initialValue: model)
        model.restart()
    }

    var body: some Scene {
        MenuBarExtra("ReelSignal", systemImage: "play.tv") {
            VStack(alignment: .leading, spacing: 12) {
                if showingSettings {
                    Button {
                        showingSettings = false
                    } label: {
                        Label("Back", systemImage: "chevron.left")
                    }
                    .keyboardShortcut(.escape, modifiers: [])
                    Divider()
                    ReelSignalSettings(presence: presence)
                } else {
                    controls
                }
            }
            .frame(width: 340, alignment: .leading)
            .padding(14)
        }
        .menuBarExtraStyle(.window)
    }

    private var controls: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(presence.status)
                .font(.headline)
                .fixedSize(horizontal: false, vertical: true)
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
            .fixedSize()
            if presence.isTesting {
                Button("End Discord Test") { presence.restart() }
            }
            Button("Settings") { showingSettings = true }
                .keyboardShortcut(",")
            Divider()
            Button("Quit ReelSignal") { presence.quit { NSApplication.shared.terminate(nil) } }
                .keyboardShortcut("q")
        }
    }
}
