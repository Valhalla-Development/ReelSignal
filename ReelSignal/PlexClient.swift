import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

actor PlexClient {
    struct Credentials: Codable, Sendable {
        static let account = "Plex server"
        let server: URL
        let token: String
        let username: String

        init(server: String, token: String, username: String) throws {
            let value = server.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let url = URL(string: value), let host = url.host, !host.isEmpty,
                  ["http", "https"].contains(url.scheme?.lowercased() ?? ""),
                  url.user == nil, url.password == nil, url.query == nil, url.fragment == nil else {
                throw Failure.invalidServer
            }
            self.server = url
            self.token = token.trimmingCharacters(in: .whitespacesAndNewlines)
            self.username = username.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !self.token.isEmpty, !self.username.isEmpty else { throw Failure.missingCredentials }
        }
    }

    enum Failure: LocalizedError {
        case invalidServer, missingCredentials, unauthorized, response

        var errorDescription: String? {
            switch self {
            case .invalidServer: "Enter an HTTP or HTTPS Plex server URL."
            case .missingCredentials: "Enter a Plex token and the username whose playback should be shared."
            case .unauthorized: "Plex did not authorize access to server sessions."
            case .response: "Plex did not return a valid response."
            }
        }
    }

    private struct Response: Decodable {
        struct Container: Decodable {
            let Metadata: [Item]?
        }
        let MediaContainer: Container
    }

    private struct Item: Decodable {
        struct User: Decodable { let title: String? }
        struct Player: Decodable { let state: String }
        struct Guid: Decodable { let id: String }

        let type: String?
        let title: String?
        let year: Int?
        let ratingKey: String?
        let grandparentRatingKey: String?
        let grandparentTitle: String?
        let parentIndex: Int?
        let index: Int?
        let duration: Int?
        let viewOffset: Int?
        let User: User?
        let Player: Player?
        let Guid: [Guid]?
    }

    private final class RejectRedirects: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
            completionHandler(nil)
        }
    }

    private let credentials: Credentials
    private let session: URLSession
    private let redirectPolicy = RejectRedirects()
    private var idsByKey: [String: [String]] = [:]

    init(credentials: Credentials, session: URLSession = .shared) {
        self.credentials = credentials
        self.session = session
    }

    func watching() async throws -> Playback? {
        let response = try await fetch("status/sessions")
        for item in response.MediaContainer.Metadata ?? [] {
            guard item.Player?.state == "playing",
                  item.User?.title?.caseInsensitiveCompare(credentials.username) == .orderedSame,
                  let duration = item.duration, duration > 0, let offset = item.viewOffset,
                  offset >= 0, offset < duration, let itemTitle = item.title else { continue }
            let content: Playback.Content
            let title: String
            let key: String?
            switch item.type {
            case "movie":
                content = .movie
                title = itemTitle
                key = item.ratingKey
            case "episode":
                guard let show = item.grandparentTitle, let season = item.parentIndex, let number = item.index else { continue }
                content = .episode(season: season, number: number, title: itemTitle)
                title = show
                key = item.grandparentRatingKey
            default: continue
            }
            let sampled = Date.now
            let inlineIDs = item.type == "movie" ? item.Guid?.map(\.id) ?? [] : []
            let ids = await externalIDs(for: key, inline: inlineIDs)
            try Task.checkCancellation()
            let imdb = ids.first { $0.hasPrefix("imdb://") }.map { String($0.dropFirst(7)) }
            let tmdb = ids.first { $0.hasPrefix("tmdb://") }.flatMap { Int($0.dropFirst(7)) }
            let link = credentials.server.appending(path: "web/index.html")
            return Playback(title: title, year: item.type == "movie" ? item.year : nil, imdbID: imdb, tmdbID: tmdb,
                            content: content, link: link,
                            startedAt: sampled.addingTimeInterval(-Double(offset) / 1000),
                            endsAt: sampled.addingTimeInterval(Double(duration - offset) / 1000),
                            linkService: "Plex",
                            sourceItemID: item.ratingKey)
        }
        return nil
    }

    private func externalIDs(for key: String?, inline: [String]) async -> [String] {
        guard let key, !key.isEmpty, key.utf8.allSatisfy({ (48...57).contains($0) }) else { return inline }
        if let saved = idsByKey[key] { return saved }
        guard let detail = try? await fetch("library/metadata/\(key)", query: [.init(name: "includeGuids", value: "1")])
        else { return inline }
        let ids = inline + (detail.MediaContainer.Metadata?.first?.Guid?.map(\.id) ?? [])
        if idsByKey.count >= 64 { idsByKey.removeAll(keepingCapacity: true) }
        idsByKey[key] = ids
        return ids
    }

    private func fetch(_ path: String, query: [URLQueryItem] = []) async throws -> Response {
        var url = URLComponents(url: credentials.server.appending(path: path), resolvingAgainstBaseURL: false)!
        if !query.isEmpty { url.queryItems = query }
        var request = URLRequest(url: url.url!, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 5)
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue(credentials.token, forHTTPHeaderField: "X-Plex-Token")
        request.setValue("ReelSignal", forHTTPHeaderField: "X-Plex-Product")
        request.setValue("org.valhalladev.ReelSignal", forHTTPHeaderField: "X-Plex-Client-Identifier")
        let (data, response) = try await session.data(for: request, delegate: redirectPolicy)
        guard let http = response as? HTTPURLResponse else { throw Failure.response }
        if [401, 403].contains(http.statusCode) { throw Failure.unauthorized }
        guard http.statusCode == 200 else { throw Failure.response }
        return try JSONDecoder().decode(Response.self, from: data)
    }
}
