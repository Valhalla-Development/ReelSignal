import AppKit
import SwiftUI

@main
struct ReelSignalApp: App {
    var body: some Scene {
        MenuBarExtra("ReelSignal", systemImage: "play.tv") {
            Text("ReelSignal is running")
            Divider()
            Button("Quit ReelSignal") {
                NSApplication.shared.terminate(nil)
            }
            .keyboardShortcut("q")
        }
        .menuBarExtraStyle(.menu)
    }
}
