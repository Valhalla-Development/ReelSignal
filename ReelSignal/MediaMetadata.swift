import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct MediaMetadata: Sendable {
    let imdbRating: Double?
    let title: String?
    let episodeTitle: String?
    let assets: DiscordActivity.Assets?
    let refreshAfter: TimeInterval
    let artworkIssue: String?
}

struct MediaMetadataClient: Sendable {
    struct Credentials: Codable, Sendable {
        static let account = "Media metadata"
        var omdbKey = ""
        var tmdbKey = ""
    }

    private enum ArtworkFailure: LocalizedError {
        case missingID, unavailable, rejectedCredentials, rateLimited, response(Int)

        var errorDescription: String? {
            switch self {
            case .missingID: "Trakt did not provide a TMDB ID for this title."
            case .unavailable: "TMDB has no artwork for this title."
            case .rejectedCredentials: "TMDB rejected the saved credential. Check it in Settings."
            case .rateLimited: "TMDB is temporarily rate limiting artwork requests."
            case .response(let status): "TMDB artwork request failed (HTTP \(status))."
            }
        }
    }

    private struct OMDbMovie: Decodable {
        let imdbRating: String?
        let Response: String
    }

    private struct TMDBShow: Decodable {
        let name: String?
    }

    private struct TMDBMovie: Decodable {
        let title: String?
        let poster_path: String?
    }

    private struct TMDBSeason: Decodable {
        struct Episode: Decodable {
            let name: String?
            let episode_number: Int
            let still_path: String?
        }

        let poster_path: String?
        let episodes: [Episode]
    }

    static var bundledTMDBKey: String {
        #if os(Linux)
        let value = ProcessInfo.processInfo.environment["REELSIGNAL_TMDB_KEY"] ?? ""
        #else
        let value = Bundle.main.object(forInfoDictionaryKey: "ReelSignalTMDBKey") as? String ?? ""
        #endif
        return value.hasPrefix("$(") ? "" : value.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    let credentials: Credentials
    var defaultTMDBKey = Self.bundledTMDBKey

    private var tmdbKey: String {
        credentials.tmdbKey.isEmpty ? defaultTMDBKey : credentials.tmdbKey
    }
    var session: URLSession = .shared
    var language = Locale.preferredLanguages.first ?? "en-US"

    func lookup(_ playback: Playback) async -> MediaMetadata {
        async let rating = Result { try await imdbRating(for: playback) }
        async let assets = Result { try await tmdbMetadata(for: playback) }
        let (ratingResult, assetResult) = await (rating, assets)
        var refreshAfter = 6.0 * 60 * 60
        if case .failure = ratingResult { refreshAfter = 60 }
        let artworkIssue: String?
        switch assetResult {
        case .success(let metadata): artworkIssue = metadata?.assets == nil && metadata != nil
            ? ArtworkFailure.unavailable.errorDescription : nil
        case .failure(let error):
            switch error as? ArtworkFailure {
            case .missingID, .unavailable:
                break
            default:
                refreshAfter = 60
            }
            artworkIssue = (error as? ArtworkFailure)?.errorDescription ?? "Could not load artwork from TMDB."
        }
        let tmdb = try? assetResult.get()
        return MediaMetadata(imdbRating: try? ratingResult.get(), title: tmdb?.title,
                             episodeTitle: tmdb?.episodeTitle, assets: tmdb?.assets,
                             refreshAfter: refreshAfter, artworkIssue: artworkIssue)
    }

    private func imdbRating(for playback: Playback) async throws -> Double? {
        guard case .movie = playback.content, let imdbID = playback.imdbID, !credentials.omdbKey.isEmpty else {
            return nil
        }
        var url = URLComponents(string: "https://www.omdbapi.com/")!
        url.queryItems = [.init(name: "apikey", value: credentials.omdbKey), .init(name: "i", value: imdbID)]
        let movie = try await fetch(OMDbMovie.self, request: URLRequest(url: url.url!, timeoutInterval: 5))
        guard movie.Response == "True" else { throw URLError(.cannotParseResponse) }
        return movie.imdbRating.flatMap(Double.init)
    }

    private func tmdbMetadata(for playback: Playback) async throws
        -> (assets: DiscordActivity.Assets?, title: String?, episodeTitle: String?)? {
        guard !tmdbKey.isEmpty else { return nil }
        guard let id = playback.tmdbID else { throw ArtworkFailure.missingID }
        switch playback.content {
        case .movie:
            let movie = try await fetch(TMDBMovie.self, request: tmdbRequest("movie/\(id)"))
            let assets = imageURL(movie.poster_path).map { DiscordActivity.Assets(large_image: $0, small_image: "play") }
            return (assets, movie.title, nil)
        case let .episode(season, number, _):
            async let show = try? fetch(TMDBShow.self, request: tmdbRequest("tv/\(id)"))
            let season = try await fetch(TMDBSeason.self, request: tmdbRequest("tv/\(id)/season/\(season)"))
            let episode = season.episodes.first { $0.episode_number == number }
            let poster = imageURL(season.poster_path)
            let still = imageURL(episode?.still_path)
            let assets = (poster ?? still).map { _ in
                DiscordActivity.Assets(large_image: poster ?? "trakt", small_image: still ?? "play")
            }
            return (assets, await show?.name, episode?.name)
        }
    }

    private func tmdbRequest(_ path: String) -> URLRequest {
        var url = URLComponents(string: "https://api.themoviedb.org/3/\(path)")!
        url.queryItems = [.init(name: "language", value: language)]
        let credential = tmdbKey
        let hasBearerPrefix = credential.lowercased().hasPrefix("bearer ")
        if hasBearerPrefix || credential.split(separator: ".").count == 3 {
            let token = hasBearerPrefix ? String(credential.dropFirst(7)).trimmingCharacters(in: .whitespaces) : credential
            var request = URLRequest(url: url.url!, timeoutInterval: 5)
            request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
            return request
        }

        url.queryItems?.append(.init(name: "api_key", value: credential))
        return URLRequest(url: url.url!, timeoutInterval: 5)
    }

    private func imageURL(_ path: String?) -> String? {
        guard let path, path.hasPrefix("/") else { return nil }
        return "https://image.tmdb.org/t/p/w500" + path
    }

    private func fetch<Value: Decodable>(_ type: Value.Type, request: URLRequest) async throws -> Value {
        let (data, response) = try await session.data(for: request)
        guard let response = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        if response.statusCode != 200 {
            guard request.url?.host == "api.themoviedb.org" else { throw URLError(.badServerResponse) }
            switch response.statusCode {
            case 401, 403: throw ArtworkFailure.rejectedCredentials
            case 404: throw ArtworkFailure.unavailable
            case 429: throw ArtworkFailure.rateLimited
            default: throw ArtworkFailure.response(response.statusCode)
            }
        }
        return try JSONDecoder().decode(type, from: data)
    }
}

private extension Result where Failure == any Error {
    init(catching work: () async throws -> Success) async {
        do { self = .success(try await work()) }
        catch { self = .failure(error) }
    }
}
