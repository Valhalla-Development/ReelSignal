import AppKit
import SwiftUI

@main
struct ReelSignalApp: App {
    @AppStorage("MovieDiscordApplicationID") private var movieApplicationID = DiscordApplication.movieID
    @AppStorage("SeriesDiscordApplicationID") private var seriesApplicationID = DiscordApplication.seriesID
    @State private var discord = DiscordRPC()
    @State private var status = "Ready"
    @State private var isUpdating = false

    var body: some Scene {
        MenuBarExtra("ReelSignal", systemImage: "play.tv") {
            Text(status)
            Divider()
            Button("Test Movie Presence") { testPresence(.movie) }
                .disabled(isUpdating)
            Button("Test TV Presence") { testPresence(.episode) }
                .disabled(isUpdating)
            Button("Clear Presence") { clearPresence() }
                .disabled(isUpdating)
            SettingsLink()
            Divider()
            Button("Quit ReelSignal") { NSApplication.shared.terminate(nil) }
                .keyboardShortcut("q")
        }
        .menuBarExtraStyle(.menu)

        Settings {
            Form {
                TextField("Movie Discord application ID", text: $movieApplicationID)
                TextField("TV Discord application ID", text: $seriesApplicationID)
            }
            .padding(20)
            .frame(width: 440)
        }
    }

    private func testPresence(_ kind: DiscordActivity.Kind) {
        let now = Date()
        let timestamps = DiscordActivity.Timestamps(start: now, end: now.addingTimeInterval(5 * 60))
        let activity: DiscordActivity
        switch kind {
        case .movie:
            activity = .movie(
                title: "WALL·E", year: 2008, rating: 8.4, timestamps: timestamps,
                assets: .init(large_image: "https://image.tmdb.org/t/p/w500/hbhFnRzzg6ZDmm8YAmxBnQpQIPh.jpg",
                              small_image: "play"),
                link: URL(string: "https://trakt.tv/movies/wall-e-2008")!
            )
        case .episode:
            activity = .episode(
                show: "Severance", year: 2022, season: 1, number: 1, title: "Good News About Hell",
                timestamps: timestamps, assets: .init(large_image: "trakt", small_image: "play"),
                link: URL(string: "https://trakt.tv/shows/severance/seasons/1/episodes/1")!
            )
        }
        let applicationID = DiscordApplication.id(for: activity.kind, movie: movieApplicationID, series: seriesApplicationID)
        updateStatus(success: "Published \(activity.details)") {
            try await discord.publish(activity, applicationID: applicationID)
        }
    }

    private func clearPresence() {
        updateStatus(success: "Presence cleared") { try await discord.clear() }
    }

    private func updateStatus(success: String, action: @escaping () async throws -> Void) {
        isUpdating = true
        Task {
            defer { isUpdating = false }
            do {
                try await action()
                status = success
            } catch {
                status = error.localizedDescription
            }
        }
    }
}
