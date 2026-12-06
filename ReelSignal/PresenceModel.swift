import Foundation
import Observation
import OSLog

@MainActor
@Observable
final class PresenceModel {
    private(set) var status = "Connect Trakt in Settings"
    private(set) var isConnected = false
    private(set) var isPaused = false
    private(set) var isTesting = false
    private(set) var artworkIssue: String?

    private let discord = DiscordRPC()
    private let logger = Logger(subsystem: "org.valhalladev.ReelSignal", category: "Playback")
    private var task: Task<Void, Never>?
    private var credentialGeneration = 0

    func resume() {
        isPaused = false
        restart()
    }

    func pause() {
        isPaused = true
        restart()
    }

    func restart() {
        isTesting = false
        artworkIssue = nil
        replaceTask {
            try? await self.discord.clear()
            guard !Task.isCancelled else { return }
            await self.syncTrakt()
        }
    }

    func connect(clientID: String, code: String, verifier: String) async throws {
        let token = try await TraktClient(clientID: clientID).signIn(code: code, verifier: verifier)
        try Task.checkCancellation()
        try Keychain.save(token, account: traktAccount(clientID))
        logger.notice("Connected to Trakt")
        resume()
    }

    func disconnect(clientID: String) throws {
        try Keychain.delete(account: traktAccount(clientID))
        credentialGeneration += 1
        isConnected = false
        restart()
    }

    func quit(_ terminate: @escaping @MainActor () -> Void) {
        replaceTask {
            try? await self.discord.clear()
            terminate()
        }
    }

    func test(_ kind: DiscordActivity.Kind) {
        isTesting = true
        replaceTask {
            let now = Date()
            let timestamps = DiscordActivity.Timestamps(start: now, end: now.addingTimeInterval(60))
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

            do {
                try await self.publish(activity)
                guard !Task.isCancelled else { return }
                self.status = "Test published: \(activity.details)"
                try await Task.sleep(for: .seconds(60))
                try? await self.discord.clear()
                self.isTesting = false
                await self.syncTrakt()
            } catch is CancellationError {
                return
            } catch {
                self.isTesting = false
                self.status = error.localizedDescription
                if self.isConnected && !self.isPaused {
                    try? await Task.sleep(for: .seconds(5))
                    if !Task.isCancelled { await self.syncTrakt() }
                }
            }
        }
    }

    private func replaceTask(with work: @escaping @MainActor () async -> Void) {
        let previous = task
        previous?.cancel()
        task = Task {
            // Let the old request unwind before clearing or replacing its Discord activity.
            await previous?.value
            guard !Task.isCancelled else { return }
            await work()
        }
    }

    private func syncTrakt() async {
        let clientID = UserDefaults.standard.string(forKey: "TraktClientID")?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let account = traktAccount(clientID)
        let savedToken: TraktClient.Token?
        do {
            savedToken = clientID.isEmpty ? nil : try Keychain.load(TraktClient.Token.self, account: account)
        } catch {
            status = error.localizedDescription
            isConnected = false
            return
        }
        isConnected = savedToken != nil
        if isPaused {
            status = "Sharing paused"
            return
        }
        guard var token = savedToken else {
            status = "Connect Trakt in Settings"
            return
        }

        let trakt = TraktClient(clientID: clientID)
        let metadataCredentials: MediaMetadataClient.Credentials?
        let metadataStorageIssue: String?
        do {
            metadataCredentials = try Keychain.load(MediaMetadataClient.Credentials.self,
                                                     account: MediaMetadataClient.Credentials.account)
            metadataStorageIssue = nil
        } catch {
            metadataCredentials = nil
            metadataStorageIssue = "Could not read the saved artwork credential from Keychain."
        }
        let metadata = MediaMetadataClient(credentials: metadataCredentials ?? .init())
        var cached: (link: URL, metadata: MediaMetadata, expires: Date)?
        while !Task.isCancelled {
            var delay = 30.0
            do {
                if token.expiresSoon {
                    token = try await refresh(using: trakt, token: token, account: account)
                }
                let playback: Playback?
                do {
                    playback = try await trakt.watching(using: token)
                } catch let failure as TraktClient.Failure where failure.status == 401 {
                    token = try await refresh(using: trakt, token: token, account: account)
                    playback = try await trakt.watching(using: token)
                }
                try Task.checkCancellation()

                if let playback {
                    let details: MediaMetadata
                    if let cached, cached.link == playback.link, cached.expires > Date.now {
                        details = cached.metadata
                    } else {
                        details = await metadata.lookup(playback)
                        try Task.checkCancellation()
                        cached = (playback.link, details, Date.now.addingTimeInterval(details.refreshAfter))
                        artworkIssue = metadataStorageIssue ?? details.artworkIssue
                        if let artworkIssue {
                            logger.notice("Artwork: \(artworkIssue, privacy: .public)")
                        } else if details.assets != nil {
                            logger.notice("TMDB returned artwork for live playback")
                        }
                    }
                    guard playback.endsAt > Date.now else {
                        try await discord.clear()
                        continue
                    }
                    let activity = playback.discordActivity(rating: details.imdbRating, assets: details.assets)
                    delay = min(15, max(1, playback.endsAt.timeIntervalSinceNow))
                    try await publish(activity)
                    if status != activity.details {
                        logger.notice("Discord accepted live Trakt playback")
                    }
                    status = activity.details
                } else {
                    try await discord.clear()
                    artworkIssue = nil
                    status = "Nothing playing on Trakt"
                }
            } catch is CancellationError {
                return
            } catch let failure as TraktClient.Failure {
                guard !Task.isCancelled else { return }
                try? await discord.clear()
                status = failure.localizedDescription
                if failure.needsSignIn {
                    try? Keychain.delete(account: account)
                    isConnected = false
                    return
                }
                delay = max(delay, failure.retryAfter ?? 0)
            } catch {
                guard !Task.isCancelled else { return }
                try? await discord.clear()
                status = error.localizedDescription
            }
            do {
                try await Task.sleep(for: .seconds(delay))
            } catch {
                return
            }
        }
    }

    private func refresh(using client: TraktClient, token: TraktClient.Token, account: String) async throws -> TraktClient.Token {
        try Task.checkCancellation()
        let generation = credentialGeneration
        // A successful exchange invalidates the old token even if playback polling is cancelled.
        let request = Task { try await client.refresh(token) }
        let refreshed = try await request.value
        guard generation == credentialGeneration else { throw CancellationError() }
        try Keychain.save(refreshed, account: account)
        try Task.checkCancellation()
        return refreshed
    }

    private func publish(_ activity: DiscordActivity) async throws {
        let defaults = UserDefaults.standard
        let movie = defaults.string(forKey: "MovieDiscordApplicationID") ?? DiscordApplication.movieID
        let series = defaults.string(forKey: "SeriesDiscordApplicationID") ?? DiscordApplication.seriesID
        let applicationID = DiscordApplication.id(for: activity.kind, movie: movie, series: series)
        try await discord.publish(activity, applicationID: applicationID)
    }

    private func traktAccount(_ clientID: String) -> String { "Trakt OAuth: " + clientID }
}
