import Foundation
import Observation
import OSLog

enum ServiceStatus: String {
    case checking = "Checking"
    case connected = "Connected"
    case offline = "Unavailable"
    case signedOut = "Signed out"
}

@MainActor
@Observable
final class PresenceModel {
    private(set) var status = "Connect Trakt in Settings"
    private(set) var hasTraktSession = false
    private(set) var traktStatus = ServiceStatus.checking
    private(set) var discordStatus = ServiceStatus.checking
    private(set) var nowPlaying: Playback?
    private(set) var metadata: MediaMetadata?
    private(set) var isPaused = false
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
        traktStatus = .checking
        nowPlaying = nil
        metadata = nil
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
        let override = clientID == TraktClient.defaultClientID ? nil : clientID
        UserDefaults.standard.set(override, forKey: TraktClient.clientIDPreference)
        logger.notice("Connected to Trakt")
        resume()
    }

    func disconnect() throws {
        try Keychain.delete(account: traktAccount(configuredTraktClientID))
        credentialGeneration += 1
        hasTraktSession = false
        restart()
    }

    func quit(_ terminate: @escaping @MainActor () -> Void) {
        replaceTask {
            try? await self.discord.clear()
            terminate()
        }
    }

    func monitorDiscord() async {
        discordStatus = .checking
        while !Task.isCancelled {
            let movieID = UserDefaults.standard.string(forKey: "MovieDiscordApplicationID") ?? DiscordApplication.movieID
            do {
                try await discord.verifyConnection(defaultID: movieID)
                try Task.checkCancellation()
                discordStatus = .connected
            } catch {
                guard !Task.isCancelled else { return }
                discordStatus = .offline
            }
            do { try await Task.sleep(for: .seconds(10)) }
            catch { return }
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
        let clientID = configuredTraktClientID
        let account = traktAccount(clientID)
        let savedToken: TraktClient.Token?
        do {
            savedToken = try Keychain.load(TraktClient.Token.self, account: account)
        } catch {
            status = error.localizedDescription
            traktStatus = .offline
            hasTraktSession = false
            return
        }
        hasTraktSession = savedToken != nil
        guard var token = savedToken else {
            traktStatus = .signedOut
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
        var cache: [URL: (metadata: MediaMetadata, expires: Date)] = [:]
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

                traktStatus = .connected
                if nowPlaying?.link != playback?.link {
                    self.metadata = nil
                    nowPlaying = playback
                }
                if let playback {
                    let details: MediaMetadata
                    if let cached = cache[playback.link], cached.expires > Date.now {
                        details = cached.metadata
                    } else {
                        details = await metadata.lookup(playback)
                        try Task.checkCancellation()
                        cache[playback.link] = (details, Date.now.addingTimeInterval(details.refreshAfter))
                        if cache.count > 32, let earliest = cache.min(by: { $0.value.expires < $1.value.expires }) {
                            cache.removeValue(forKey: earliest.key)
                        }
                        artworkIssue = metadataStorageIssue ?? details.artworkIssue
                        if let artworkIssue {
                            logger.notice("Artwork: \(artworkIssue, privacy: .public)")
                        } else if details.assets != nil {
                            logger.notice("TMDB returned artwork for live playback")
                        }
                    }
                    guard playback.endsAt > Date.now else {
                        nowPlaying = nil
                        self.metadata = nil
                        try await discord.clear()
                        continue
                    }
                    let localized = playback.localized(using: details)
                    nowPlaying = localized
                    artworkIssue = metadataStorageIssue ?? details.artworkIssue
                    let activity = localized.discordActivity(rating: details.imdbRating, assets: details.assets)
                    delay = min(15, max(1, playback.endsAt.timeIntervalSinceNow))
                    self.metadata = details
                    if !isPaused {
                        do {
                            try await publish(activity)
                            discordStatus = .connected
                            if status != activity.details { logger.notice("Discord accepted live Trakt playback") }
                        } catch {
                            discordStatus = .offline
                        }
                    }
                    status = activity.details
                } else {
                    try? await discord.clearPublishedActivity()
                    artworkIssue = nil
                    status = "Nothing playing on Trakt"
                }
            } catch is CancellationError {
                return
            } catch let failure as TraktClient.Failure {
                guard !Task.isCancelled else { return }
                nowPlaying = nil
                self.metadata = nil
                traktStatus = .offline
                try? await discord.clear()
                status = failure.localizedDescription
                if failure.needsSignIn {
                    try? Keychain.delete(account: account)
                    hasTraktSession = false
                    traktStatus = .signedOut
                    return
                }
                delay = max(delay, failure.retryAfter ?? 0)
            } catch {
                guard !Task.isCancelled else { return }
                nowPlaying = nil
                self.metadata = nil
                traktStatus = .offline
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

    private var configuredTraktClientID: String {
        TraktClient.resolvedClientID(UserDefaults.standard.string(forKey: TraktClient.clientIDPreference))
    }

    private func traktAccount(_ clientID: String) -> String { "Trakt OAuth: " + clientID }
}
