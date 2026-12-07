#if canImport(CryptoKit)
import CryptoKit
#else
import Crypto
#endif
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct TraktClient: Sendable {
    // This public OAuth client uses PKCE and does not require an embedded client secret.
    static let defaultClientID = "bA5xVz5LdeMpZRpf01CNsjrXVyhMb-g8XaccMss2Zqw"
    static let clientIDPreference = "TraktClientID"

    static func resolvedClientID(_ override: String?) -> String {
        let value = override?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return value.isEmpty ? defaultClientID : value
    }

    struct Failure: LocalizedError {
        let status: Int
        var retryAfter: TimeInterval?
        var invalidGrant = false

        var needsSignIn: Bool { status == 401 || invalidGrant }

        var errorDescription: String? {
            if needsSignIn { return "Trakt authorization expired. Sign in again." }
            return switch status {
            case 403: "This Trakt app or account cannot access playback."
            case 429: "Trakt is rate limiting requests."
            default: "Trakt returned HTTP \(status)."
            }
        }
    }

    struct SignIn {
        static let scheme = "reelsignal"
        static let redirect = "reelsignal://trakt"
        private let state = UUID().uuidString
        let verifier = UUID().uuidString + UUID().uuidString

        func url(clientID: String) -> URL {
            let digest = Data(SHA256.hash(data: Data(verifier.utf8)))
            let challenge = digest.base64EncodedString()
                .replacingOccurrences(of: "+", with: "-")
                .replacingOccurrences(of: "/", with: "_")
                .replacingOccurrences(of: "=", with: "")
            var url = URLComponents(string: "https://auth.trakt.tv/oauth/authorize")!
            url.queryItems = [
                .init(name: "response_type", value: "code"), .init(name: "client_id", value: clientID),
                .init(name: "redirect_uri", value: Self.redirect), .init(name: "state", value: state),
                .init(name: "code_challenge", value: challenge), .init(name: "code_challenge_method", value: "S256")
            ]
            return url.url!
        }

        func code(from callback: URL) throws -> String {
            guard callback.scheme == Self.scheme, callback.host == "trakt",
                  let query = URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems,
                  query.first(where: { $0.name == "state" })?.value == state,
                  let code = query.first(where: { $0.name == "code" })?.value, !code.isEmpty else {
                throw SignInError.invalidCallback
            }
            return code
        }
    }

    enum SignInError: LocalizedError {
        case invalidCallback, invalidToken

        var errorDescription: String? {
            switch self {
            case .invalidCallback: "Trakt did not return a valid sign-in response."
            case .invalidToken: "Trakt did not return a valid token."
            }
        }
    }

    struct Token: Codable, Sendable {
        let access_token: String
        let refresh_token: String
        let expires_in: TimeInterval
        let created_at: TimeInterval

        var expiresSoon: Bool { created_at + expires_in < Date().timeIntervalSince1970 + 60 }
    }

    private struct WatchingResponse: Decodable {
        struct Title: Decodable {
            struct IDs: Decodable {
                let trakt: Int?
                let slug: String?
                let imdb: String?
                let tmdb: Int?
            }

            let title: String
            let year: Int?
            let runtime: Int?
            let ids: IDs
        }

        struct Episode: Decodable {
            let title: String?
            let season: Int
            let number: Int
            let runtime: Int?
        }

        let started_at: String
        let expires_at: String
        let movie: Title?
        let show: Title?
        let episode: Episode?
    }

    private struct OAuthError: Decodable {
        let error: String
    }

    let clientID: String
    var session: URLSession = .shared

    func signIn(code: String, verifier: String) async throws -> Token {
        try await token(parameters: [
            "grant_type": "authorization_code", "code": code, "code_verifier": verifier,
            "redirect_uri": SignIn.redirect
        ])
    }

    func refresh(_ token: Token) async throws -> Token {
        try await self.token(parameters: [
            "grant_type": "refresh_token", "refresh_token": token.refresh_token
        ])
    }

    func watching(using token: Token) async throws -> Playback? {
        var request = URLRequest(url: URL(string: "https://api.trakt.tv/users/me/watching?extended=full")!, timeoutInterval: 10)
        request.cachePolicy = .reloadIgnoringLocalCacheData
        request.setValue("Bearer \(token.access_token)", forHTTPHeaderField: "Authorization")
        request.setValue("2", forHTTPHeaderField: "trakt-api-version")
        request.setValue(clientID, forHTTPHeaderField: "trakt-api-key")
        let (data, response) = try await sendPlayback(request)
        guard response.statusCode != 204 else { return nil }

        let item = try JSONDecoder().decode(WatchingResponse.self, from: data)
        guard let start = Self.date(item.started_at), let end = Self.date(item.expires_at) else {
            throw DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "Invalid playback timestamps"))
        }
        guard end > max(start, Date()) else { return nil }

        if let movie = item.movie {
            return Playback(title: movie.title, year: movie.year, imdbID: movie.ids.imdb, tmdbID: movie.ids.tmdb,
                            content: .movie, link: link("movies", movie), startedAt: progressStart(runtime: movie.runtime, fallback: start, end: end), endsAt: end)
        }
        if let show = item.show, let episode = item.episode {
            let episodeLink = link("shows", show)
                .appendingPathComponent("seasons").appendingPathComponent(String(episode.season))
                .appendingPathComponent("episodes").appendingPathComponent(String(episode.number))
            return Playback(title: show.title, year: show.year, imdbID: show.ids.imdb, tmdbID: show.ids.tmdb,
                            content: .episode(season: episode.season, number: episode.number, title: episode.title),
                            link: episodeLink, startedAt: progressStart(runtime: [episode.runtime, show.runtime].compactMap { $0 }.first { $0 > 0 },
                                                     fallback: start, end: end), endsAt: end)
        }
        return nil
    }

    private func progressStart(runtime: Int?, fallback: Date, end: Date) -> Date {
        guard let runtime, runtime > 0 else { return fallback }
        return end.addingTimeInterval(-Double(runtime) * 60)
    }

    private func token(parameters: [String: String]) async throws -> Token {
        var body = parameters
        body["client_id"] = clientID
        var request = URLRequest(url: URL(string: "https://auth.trakt.tv/oauth/token")!, timeoutInterval: 15)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(body)
        let (data, _) = try await send(request)
        let token = try JSONDecoder().decode(Token.self, from: data)
        guard !token.access_token.isEmpty, !token.refresh_token.isEmpty, token.expires_in > 0 else {
            throw SignInError.invalidToken
        }
        return token
    }

    private func sendPlayback(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        for delay in [0.25, 0.5] {
            do {
                return try await send(request)
            } catch let failure as Failure where failure.retryAfter == nil &&
                (failure.status == 408 || (500...599).contains(failure.status)) {
                try await Task.sleep(for: .seconds(delay * Double.random(in: 0.8...1.2)))
            } catch let error as URLError where [.timedOut, .networkConnectionLost, .cannotConnectToHost,
                                                  .notConnectedToInternet].contains(error.code) {
                try await Task.sleep(for: .seconds(delay * Double.random(in: 0.8...1.2)))
            }
        }
        return try await send(request)
    }

    private func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        let (data, response) = try await session.data(for: request)
        guard let response = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        guard (200..<300).contains(response.statusCode) else {
            let delay = response.value(forHTTPHeaderField: "Retry-After").flatMap(TimeInterval.init)
            let oauthError = try? JSONDecoder().decode(OAuthError.self, from: data)
            throw Failure(status: response.statusCode, retryAfter: delay, invalidGrant: oauthError?.error == "invalid_grant")
        }
        return (data, response)
    }

    private static func date(_ value: String) -> Date? {
        (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(value))
            ?? (try? Date.ISO8601FormatStyle().parse(value))
    }

    private func link(_ section: String, _ title: WatchingResponse.Title) -> URL {
        let base = URL(string: "https://trakt.tv")!
        guard let id = title.ids.slug ?? title.ids.trakt.map(String.init) else { return base }
        return base.appendingPathComponent(section).appendingPathComponent(id)
    }
}
