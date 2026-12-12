import Foundation
import Observation
#if canImport(OSLog)
import OSLog
#endif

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
    private(set) var plexStatus = ServiceStatus.signedOut {
        didSet {
            if oldValue != plexStatus { DiagnosticLog.record("Plex", plexStatus.rawValue) }
        }
    }
    private(set) var hasJellyfinSession = false
    private(set) var jellyfinStatus = ServiceStatus.signedOut {
        didSet {
            if oldValue != jellyfinStatus { DiagnosticLog.record("Jellyfin", jellyfinStatus.rawValue) }
        }
    }
    private(set) var jellyfinCode: String?
    private(set) var connectingJellyfin = false
    private(set) var jellyfinError: String?
    private static let sourcePreferenceKey = "PreferredPlaybackSource"
    private(set) var preferredSource = UserDefaults.standard.string(forKey: sourcePreferenceKey)
        .flatMap(PlaybackSource.init(rawValue:))
    var connectedSources: [PlaybackSource] {
        PlaybackSource.allCases.filter {
            switch $0 {
            case .plex: hasPlexSession
            case .jellyfin: hasJellyfinSession
            case .trakt: hasTraktSession
            }
        }
    }
    var hasPlaybackSource: Bool { !connectedSources.isEmpty }
    var selectedSource: PlaybackSource? {
        preferredSource.flatMap { connectedSources.contains($0) ? $0 : nil }
    }
    var playbackStatus: ServiceStatus {
        switch selectedSource {
        case .plex: return plexStatus
        case .jellyfin: return jellyfinStatus
        case .trakt: return traktStatus
        case nil: break
        }
        let statuses = [traktStatus, plexStatus, jellyfinStatus]
        return [.connected, .checking, .offline, .signedOut].first { statuses.contains($0) } ?? .signedOut
    }
    private(set) var traktStatus = ServiceStatus.checking {
        didSet {
            if oldValue != traktStatus { DiagnosticLog.record("Trakt", traktStatus.rawValue) }
        }
    }
    private(set) var discordStatus = ServiceStatus.checking {
        didSet {
            if oldValue != discordStatus { DiagnosticLog.record("Discord", discordStatus.rawValue) }
        }
    }
    private(set) var nowPlaying: Playback?
    private(set) var metadata: MediaMetadata?
    private(set) var isPaused = false
    private(set) var artworkIssue: String?

    private let discord = DiscordRPC()
    private let logger = Logger(subsystem: "org.valhalladev.ReelSignal", category: "Playback")
    private var task: Task<Void, Never>?
    private var credentialGeneration = 0
    private var jellyfinSignIn: Task<Void, Never>?

    func selectSource(_ source: PlaybackSource?) {
        guard preferredSource != source else { return }
        DiagnosticLog.record("Playback", "Source: " + (source?.rawValue ?? "Automatic"))
        preferredSource = source
        UserDefaults.standard.set(source?.rawValue, forKey: Self.sourcePreferenceKey)
        restart()
    }

    func resume() {
        DiagnosticLog.record("Discord", "Sharing resumed")
        isPaused = false
        restart()
    }

    func pause() {
        DiagnosticLog.record("Discord", "Sharing paused")
        isPaused = true
        restart()
    }

    func restart() {
        traktStatus = .checking
        if hasPlexSession { plexStatus = .checking }
        if hasJellyfinSession { jellyfinStatus = .checking }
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
        try CredentialStore.standard.save(token, account: traktAccount(clientID))
        let override = clientID == TraktClient.defaultClientID ? nil : clientID
        UserDefaults.standard.set(override, forKey: TraktClient.clientIDPreference)
        logger.notice("Connected to Trakt")
        resume()
    }

    func disconnect() throws {
        try CredentialStore.standard.delete(account: traktAccount(configuredTraktClientID))
        credentialGeneration += 1
        hasTraktSession = false
        restart()
    }

    func connectPlex(_ credentials: PlexClient.Credentials) async throws {
        _ = try await PlexClient(credentials: credentials).watching()
        try Task.checkCancellation()
        try CredentialStore.standard.save(credentials, account: PlexClient.Credentials.account)
        hasPlexSession = true
        restart()
    }

    func disconnectPlex() throws {
        try CredentialStore.standard.delete(account: PlexClient.Credentials.account)
        hasPlexSession = false
        plexStatus = .signedOut
        restart()
    }

    func connectJellyfin(server: String, username: String? = nil, password: String = "") {
        guard !connectingJellyfin else { return }
        connectingJellyfin = true
        jellyfinError = nil
        jellyfinSignIn = Task {
            defer {
                if !Task.isCancelled {
                    connectingJellyfin = false
                    jellyfinCode = nil
                    jellyfinSignIn = nil
                }
            }
            do {
                let client = try JellyfinClient(server: server)
                let credentials: JellyfinClient.Credentials
                if let username {
                    credentials = try await client.authenticate(username: username, password: password)
                } else {
                    credentials = try await approveJellyfinQuickConnect(client)
                }
                try Task.checkCancellation()
                try CredentialStore.standard.save(credentials, account: JellyfinClient.Credentials.account)
                hasJellyfinSession = true
                restart()
            } catch {
                if !Task.isCancelled { jellyfinError = error.localizedDescription }
            }
        }
    }

    private func approveJellyfinQuickConnect(_ client: JellyfinClient) async throws -> JellyfinClient.Credentials {
        let challenge = try await client.initiate()
        try Task.checkCancellation()
        jellyfinCode = challenge.Code
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(120)
        while clock.now < deadline {
            try await Task.sleep(for: .seconds(3))
            if try await client.check(challenge) {
                return try await client.authenticate(challenge)
            }
        }
        throw JellyfinClient.Failure.expired
    }

    func cancelJellyfinSignIn() {
        jellyfinSignIn?.cancel()
        jellyfinSignIn = nil
        jellyfinCode = nil
        connectingJellyfin = false
        jellyfinError = nil
    }

    func disconnectJellyfin() {
        jellyfinError = nil
        do {
            try CredentialStore.standard.delete(account: JellyfinClient.Credentials.account)
            hasJellyfinSession = false
            jellyfinStatus = .signedOut
            restart()
        } catch {
            jellyfinError = error.localizedDescription
        }
    }

    func quit(_ terminate: @escaping @MainActor () -> Void) {
        cancelJellyfinSignIn()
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
        var jellyfin: JellyfinClient?
        var traktIssue: String?
        var plexIssue: String?
        var jellyfinIssue: String?
        do {
            token = try CredentialStore.standard.load(TraktClient.Token.self, account: account)
            hasTraktSession = token != nil
            traktStatus = hasTraktSession ? .checking : .signedOut
        } catch {
            hasTraktSession = false
            traktStatus = .offline
            traktIssue = error.localizedDescription
                    DiagnosticLog.record("Trakt", "Playback lookup failed: " + DiagnosticLog.reason(error))
        }
        do {
            let credentials = try CredentialStore.standard.load(PlexClient.Credentials.self, account: PlexClient.Credentials.account)
            plex = credentials.map { PlexClient(credentials: $0) }
            hasPlexSession = plex != nil
            plexStatus = hasPlexSession ? .checking : .signedOut
        } catch {
            hasPlexSession = false
            plexStatus = .offline
            plexIssue = error.localizedDescription
                    DiagnosticLog.record("Plex", "Playback lookup failed: " + DiagnosticLog.reason(error))
        }

        do {
            let credentials = try CredentialStore.standard.load(JellyfinClient.Credentials.self, account: JellyfinClient.Credentials.account)
            jellyfin = credentials.map { JellyfinClient(credentials: $0) }
            hasJellyfinSession = jellyfin != nil
            jellyfinStatus = hasJellyfinSession ? .checking : .signedOut
        } catch {
            hasJellyfinSession = false
            jellyfinStatus = .offline
            jellyfinIssue = error.localizedDescription
                    DiagnosticLog.record("Jellyfin", "Playback lookup failed: " + DiagnosticLog.reason(error))
            jellyfinError = jellyfinIssue
        }

        let trakt = TraktClient(clientID: clientID)
        let metadataCredentials: MediaMetadataClient.Credentials?
        let metadataStorageIssue: String?
        do {
            metadataCredentials = try CredentialStore.standard.load(MediaMetadataClient.Credentials.self,
                                                     account: MediaMetadataClient.Credentials.account)
            metadataStorageIssue = nil
        } catch {
            metadataCredentials = nil
            metadataStorageIssue = "Could not read the saved artwork credential."
        }
        let metadata = MediaMetadataClient(credentials: metadataCredentials ?? .init())
        var cache: [String: (metadata: MediaMetadata, expires: Date)] = [:]
        var nextTraktPoll = Date.distantPast
        var lastRatingDiagnostic: String?
        while !Task.isCancelled {
            var delay = plex == nil && jellyfin == nil ? 30.0 : 10.0
            var plexPlayback: Playback?
            var jellyfinPlayback: Playback?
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
                    DiagnosticLog.record("Plex", "Playback lookup failed: " + DiagnosticLog.reason(error))
                }
            }
            if let jellyfin {
                do {
                    jellyfinPlayback = try await jellyfin.watching()
                    try Task.checkCancellation()
                    jellyfinStatus = .connected
                    jellyfinIssue = nil
                    jellyfinError = nil
                } catch {
                    guard !Task.isCancelled else { return }
                    jellyfinStatus = .offline
                    jellyfinIssue = error.localizedDescription
                    DiagnosticLog.record("Jellyfin", "Playback lookup failed: " + DiagnosticLog.reason(error))
                    jellyfinError = jellyfinIssue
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
                    DiagnosticLog.record("Trakt", "Playback lookup failed: " + DiagnosticLog.reason(error))
                    let failure = error as? TraktClient.Failure
                    if failure?.needsSignIn == true {
                        try? CredentialStore.standard.delete(account: account)
                        token = nil
                        hasTraktSession = false
                        traktStatus = .signedOut
                    }
                    nextTraktPoll = Date.now.addingTimeInterval(max(30, failure?.retryAfter ?? 0))
                    if plex == nil && jellyfin == nil { delay = max(delay, failure?.retryAfter ?? 0) }
                }
            }

            do {
                var reports: [PlaybackSource: Playback] = [:]
                reports[.plex] = plexPlayback
                reports[.jellyfin] = jellyfinPlayback
                reports[.trakt] = traktPlayback
                let playback = PlaybackSource.preferredPlayback(from: reports, selected: selectedSource)
                if nowPlaying?.metadataKey != playback?.metadataKey {
                    lastRatingDiagnostic = nil
                    DiagnosticLog.record("Playback", playback == nil ? "Playback stopped" : "Active title changed")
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
                        if let issue = details.artworkIssue { DiagnosticLog.record("TMDB", issue) }
                        if let artworkIssue {
                            #if os(Linux)
                            logger.notice("Artwork: \(artworkIssue)")
                            #else
                            logger.notice("Artwork: \(artworkIssue, privacy: .public)")
                            #endif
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
                    if let diagnostic = details.ratingDiagnostic, diagnostic != lastRatingDiagnostic {
                        DiagnosticLog.record("Ratings", diagnostic)
                        lastRatingDiagnostic = diagnostic
                    }
                    let localized = playback.localized(using: details)
                    nowPlaying = localized
                    artworkIssue = metadataStorageIssue ?? details.artworkIssue
                    let activity = localized.discordActivity(rating: details.rating, assets: details.assets,
                                                             ratingIsTMDB: details.tmdbRating != nil)
                    delay = min(delay, 15, max(1, playback.endsAt.timeIntervalSinceNow))
                    self.metadata = details
                    if !isPaused {
                        do {
                            try await publish(activity)
                            discordStatus = .connected
                            if status != activity.details {
                                logger.notice("Discord accepted live playback")
                                DiagnosticLog.record("Discord", "Published playback activity")
                            }
                        } catch {
                            discordStatus = .offline
                        }
                    }
                    status = activity.details
                } else {
                    try? await discord.clearPublishedActivity()
                    artworkIssue = nil
                    let issue = switch selectedSource {
                    case .plex: plexIssue
                    case .jellyfin: jellyfinIssue
                    case .trakt: traktIssue
                    case nil: plexIssue ?? jellyfinIssue ?? traktIssue
                    }
                    status = issue ?? "Nothing playing"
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
        try CredentialStore.standard.save(refreshed, account: account)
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
