import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

actor JellyfinClient {
    struct Credentials: Codable, Sendable {
        static let account = "Jellyfin server"
        let server: URL
        let deviceID: String
        let accessToken: String
        let userID: String
    }

    struct QuickConnect: Decodable, Sendable {
        let Code: String
        let Secret: String
    }

    enum Failure: LocalizedError {
        case invalidServer, expired, unauthorized, quickConnectUnavailable, initiationMethodUnsupported, response

        var errorDescription: String? {
            switch self {
            case .invalidServer: "Enter a Jellyfin hostname or an HTTP or HTTPS server URL."
            case .expired: "The Quick Connect code expired. Request a new one."
            case .unauthorized: "Jellyfin did not authorize this request."
            case .quickConnectUnavailable: "Quick Connect is unavailable. Check that it’s enabled on the server."
            case .initiationMethodUnsupported: "Jellyfin did not accept the Quick Connect initiation method."
            case .response: "Jellyfin did not return a valid response."
            }
        }
    }

    private struct AuthorizationState: Decodable { let Authenticated: Bool }
    private struct Login: Decodable {
        struct UserInfo: Decodable { let Id: String }
        let AccessToken: String
        let User: UserInfo
    }

    private struct Session: Decodable {
        struct PlayerState: Decodable {
            let PositionTicks: Int64?
            let IsPaused: Bool?
        }

        let UserId: String?
        let NowPlayingItem: Item?
        let PlayState: PlayerState?
    }

    private struct Item: Decodable {
        let Id: String?
        let Name: String?
        let `Type`: String?
        let SeriesId: String?
        let SeriesName: String?
        let IndexNumber: Int?
        let ParentIndexNumber: Int?
        let ProductionYear: Int?
        let RunTimeTicks: Int64?
        let ProviderIds: [String: String]?
    }

    private struct Items: Decodable { let Items: [Item] }

    private final class RejectRedirects: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
            completionHandler(nil)
        }
    }

    private let server: URL
    private let deviceID: String
    private let session: URLSession
    private let credential: Credentials?
    private let redirectPolicy = RejectRedirects()
    private var providerIDs: [String: [String: String]] = [:]

    init(server value: String, deviceID: String = UUID().uuidString, session: URLSession = .shared) throws {
        let address = value.trimmingCharacters(in: .whitespacesAndNewlines)
        let serverAddress = address.contains("://") ? address : "https://" + address
        guard let url = URL(string: serverAddress),
              let host = url.host, !host.isEmpty, ["http", "https"].contains(url.scheme?.lowercased() ?? ""),
              url.user == nil, url.password == nil, url.query == nil, url.fragment == nil else {
            throw Failure.invalidServer
        }
        server = url
        self.deviceID = deviceID
        self.session = session
        credential = nil
    }

    init(credentials: Credentials, session: URLSession = .shared) {
        server = credentials.server
        deviceID = credentials.deviceID
        self.session = session
        credential = credentials
    }

    func initiate() async throws -> QuickConnect {
        let challenge: QuickConnect
        do {
            challenge = try await fetch(QuickConnect.self, path: "QuickConnect/Initiate", post: [:])
        } catch Failure.initiationMethodUnsupported {
            // Older Jellyfin versions expose initiation as GET.
            challenge = try await fetch(QuickConnect.self, path: "QuickConnect/Initiate")
        }
        guard !challenge.Code.isEmpty, !challenge.Secret.isEmpty else { throw Failure.response }
        return challenge
    }

    func check(_ challenge: QuickConnect) async throws -> Bool {
        let state = try await fetch(AuthorizationState.self, path: "QuickConnect/Connect",
                                    query: [.init(name: "Secret", value: challenge.Secret)])
        return state.Authenticated
    }

    func authenticate(_ challenge: QuickConnect) async throws -> Credentials {
        try await authenticate(path: "Users/AuthenticateWithQuickConnect", body: ["Secret": challenge.Secret])
    }

    func authenticate(username: String, password: String) async throws -> Credentials {
        try await authenticate(path: "Users/AuthenticateByName", body: ["Username": username, "Pw": password])
    }

    private func authenticate(path: String, body: [String: String]) async throws -> Credentials {
        let login = try await fetch(Login.self, path: path, post: body)
        guard !login.AccessToken.isEmpty, !login.User.Id.isEmpty else { throw Failure.response }
        return Credentials(server: server, deviceID: deviceID, accessToken: login.AccessToken, userID: login.User.Id)
    }

    func watching() async throws -> Playback? {
        guard let credential else { throw Failure.unauthorized }
        let sessions = try await fetch([Session].self, path: "Sessions")
        for session in sessions {
            guard session.UserId == credential.userID, let item = session.NowPlayingItem,
                  let name = item.Name, let duration = item.RunTimeTicks, duration > 0,
                  session.PlayState?.IsPaused == false, let offset = session.PlayState?.PositionTicks,
                  offset >= 0, offset < duration else { continue }
            let title: String
            let content: Playback.Content
            let providerItem: String?
            let inlineIDs: [String: String]
            switch item.Type {
            case "Movie":
                title = name
                content = .movie
                providerItem = item.Id
                inlineIDs = item.ProviderIds ?? [:]
            case "Episode":
                guard let show = item.SeriesName, let season = item.ParentIndexNumber,
                      let number = item.IndexNumber else { continue }
                title = show
                content = .episode(season: season, number: number, title: name)
                providerItem = item.SeriesId
                inlineIDs = [:]
            default: continue
            }

            let sampled = Date.now
            let ids = await externalIDs(item: providerItem, inline: inlineIDs)
            try Task.checkCancellation()
            var link = URLComponents(url: server.appending(path: "web/index.html"), resolvingAgainstBaseURL: false)!
            if let itemID = item.Id, !itemID.isEmpty, UUID(uuidString: itemID) != nil || itemID.utf8.allSatisfy({
                (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0)
            }) {
                link.fragment = "/details?id=" + itemID
            }
            return Playback(title: title, year: item.Type == "Movie" ? item.ProductionYear : nil,
                            imdbID: ids["Imdb"], tmdbID: ids["Tmdb"].flatMap(Int.init),
                            content: content, link: link.url!,
                            startedAt: sampled.addingTimeInterval(-Double(offset) / 10_000_000),
                            endsAt: sampled.addingTimeInterval(Double(duration - offset) / 10_000_000),
                            linkService: "Jellyfin", sourceItemID: item.Id)
        }
        return nil
    }

    private func externalIDs(item: String?, inline: [String: String]) async -> [String: String] {
        guard let item, inline["Imdb"] == nil || inline["Tmdb"] == nil else { return inline }
        if let cached = providerIDs[item] { return cached }
        guard let result = try? await fetch(Items.self, path: "Items", query: [
            .init(name: "ids", value: item), .init(name: "fields", value: "ProviderIds")
        ]) else { return inline }
        let ids = inline.merging(result.Items.first?.ProviderIds ?? [:]) { original, _ in original }
        if providerIDs.count >= 64 { providerIDs.removeAll(keepingCapacity: true) }
        providerIDs[item] = ids
        return ids
    }

    private func fetch<Value: Decodable>(_ type: Value.Type, path: String, query: [URLQueryItem] = [],
                                         post: [String: String]? = nil) async throws -> Value {
        var url = URLComponents(url: server.appending(path: path), resolvingAgainstBaseURL: false)!
        if !query.isEmpty { url.queryItems = query }
        var request = URLRequest(url: url.url!, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 5)
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        var auth = #"MediaBrowser Client="ReelSignal", Device="Mac", DeviceId="\#(deviceID)", Version="1.0""#
        if let credential { auth += #", Token="\#(credential.accessToken)""# }
        request.setValue(auth, forHTTPHeaderField: "Authorization")
        if let post {
            request.httpMethod = "POST"
            request.httpBody = try JSONEncoder().encode(post)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await session.data(for: request, delegate: redirectPolicy)
        guard let http = response as? HTTPURLResponse else { throw Failure.response }
        if path == "QuickConnect/Connect", [404, 410].contains(http.statusCode) { throw Failure.expired }
        if path == "QuickConnect/Initiate" {
            if http.statusCode == 405, post != nil { throw Failure.initiationMethodUnsupported }
            if [400, 401, 403, 404].contains(http.statusCode) { throw Failure.quickConnectUnavailable }
        }
        if [401, 403].contains(http.statusCode) { throw Failure.unauthorized }
        guard http.statusCode == 200 else { throw Failure.response }
        return try JSONDecoder().decode(Value.self, from: data)
    }
}
