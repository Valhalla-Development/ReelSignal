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
    private(set) var status = "Connect a playback source in Settings"
    private(set) var hasTraktSession = false
    private(set) var hasPlexSession = false
    private(set) var plexStatus = ServiceStatus.signedOut
    var hasPlaybackSource: Bool { hasTraktSession || hasPlexSession }
    var playbackStatus: ServiceStatus {
        let statuses = [traktStatus, plexStatus]
        return [.connected, .checking, .offline, .signedOut].first { statuses.contains($0) } ?? .signedOut
    }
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
        if hasPlexSession { plexStatus = .checking }
        nowPlaying = nil
        metadata = nil
        artworkIssue = nil
        replaceTask {
            try? await self.discord.clear()
            guard !Task.isCancelled else { return }
            await self.syncPlayback()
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

    func connectPlex(_ credentials: PlexClient.Credentials) async throws {
        _ = try await PlexClient(credentials: credentials).watching()
        try Task.checkCancellation()
        try Keychain.save(credentials, account: PlexClient.Credentials.account)
        hasPlexSession = true
        restart()
    }

    func disconnectPlex() throws {
        try Keychain.delete(account: PlexClient.Credentials.account)
        hasPlexSession = false
        plexStatus = .signedOut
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

    private func syncPlayback() async {
        let clientID = configuredTraktClientID
        let account = traktAccount(clientID)
        var token: TraktClient.Token?
        var plex: PlexClient?
        var traktIssue: String?
        var plexIssue: String?
        do {
            token = try Keychain.load(TraktClient.Token.self, account: account)
            hasTraktSession = token != nil
            traktStatus = hasTraktSession ? .checking : .signedOut
        } catch {
            hasTraktSession = false
            traktStatus = .offline
            traktIssue = error.localizedDescription
        }
        do {
            let credentials = try Keychain.load(PlexClient.Credentials.self, account: PlexClient.Credentials.account)
            plex = credentials.map { PlexClient(credentials: $0) }
            hasPlexSession = plex != nil
            plexStatus = hasPlexSession ? .checking : .signedOut
        } catch {
            hasPlexSession = false
            plexStatus = .offline
            plexIssue = error.localizedDescription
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
        var cache: [String: (metadata: MediaMetadata, expires: Date)] = [:]
        var nextTraktPoll = Date.distantPast
        while !Task.isCancelled {
            var delay = plex == nil ? 30.0 : 10.0
            var plexPlayback: Playback?
            var traktPlayback: Playback?
            if let plex {
                do {
                    plexPlayback = try await plex.watching()
                    try Task.checkCancellation()
                    plexStatus = .connected
                    plexIssue = nil
                } catch {
                    guard !Task.isCancelled else { return }
                    plexStatus = .offline
                    plexIssue = error.localizedDescription
                }
            }
            if var current = token, Date.now >= nextTraktPoll {
                do {
                    if current.expiresSoon {
                        current = try await refresh(using: trakt, token: current, account: account)
                        token = current
                    }
                    do {
                        traktPlayback = try await trakt.watching(using: current)
                    } catch let failure as TraktClient.Failure where failure.status == 401 {
                        current = try await refresh(using: trakt, token: current, account: account)
                        token = current
                        traktPlayback = try await trakt.watching(using: current)
                    }
                    try Task.checkCancellation()
                    traktStatus = .connected
                    traktIssue = nil
                } catch {
                    guard !Task.isCancelled else { return }
                    traktStatus = .offline
                    traktIssue = error.localizedDescription
                    let failure = error as? TraktClient.Failure
                    if failure?.needsSignIn == true {
                        try? Keychain.delete(account: account)
                        token = nil
                        hasTraktSession = false
                        traktStatus = .signedOut
                    }
                    nextTraktPoll = Date.now.addingTimeInterval(max(30, failure?.retryAfter ?? 0))
                    if plex == nil { delay = max(delay, failure?.retryAfter ?? 0) }
                }
            }

            do {
                let playback = plexPlayback ?? traktPlayback
                if nowPlaying?.metadataKey != playback?.metadataKey {
                    self.metadata = nil
                    nowPlaying = playback
                }
                if let playback {
                    let details: MediaMetadata
                    if let cached = cache[playback.metadataKey], cached.expires > Date.now {
                        details = cached.metadata
                    } else {
                        details = await metadata.lookup(playback)
                        try Task.checkCancellation()
                        cache[playback.metadataKey] = (details, Date.now.addingTimeInterval(details.refreshAfter))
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
                    delay = min(delay, 15, max(1, playback.endsAt.timeIntervalSinceNow))
                    self.metadata = details
                    if !isPaused {
                        do {
                            try await publish(activity)
                            discordStatus = .connected
                            if status != activity.details { logger.notice("Discord accepted live playback") }
                        } catch {
                            discordStatus = .offline
                        }
                    }
                    status = activity.details
                } else {
                    try? await discord.clearPublishedActivity()
                    artworkIssue = nil
                    status = plexIssue ?? traktIssue ?? "Nothing playing"
                }
            } catch {
                guard !Task.isCancelled else { return }
                discordStatus = .offline
            }
            if !hasPlaybackSource { return }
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
