import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct MediaMetadata: Sendable {
    let imdbRating: Double?
    let tmdbRating: Double?
    var rating: Double? { imdbRating ?? tmdbRating }
    let title: String?
    let episodeTitle: String?
    let assets: DiscordActivity.Assets?
    let refreshAfter: TimeInterval
    let artworkIssue: String?
    let ratingDiagnostic: String?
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
            case .missingID: "The playback service did not provide an ID TMDB can use."
            case .unavailable: "TMDB has no artwork for this title."
            case .rejectedCredentials: "TMDB rejected the saved credential. Check it in Settings."
            case .rateLimited: "TMDB is temporarily rate limiting artwork requests."
            case .response(let status): "TMDB artwork request failed (HTTP \(status))."
            }
        }
    }

    private enum OMDbFailure: Error {
        case rejected, http(Int)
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
        let vote_average: Double?
        let vote_count: Int?
    }

    private struct TMDBFind: Decodable {
        let movie_results: [TMDBMovie]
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
        let imdb = try? ratingResult.get()
        let fallback = imdb == nil ? tmdb?.rating : nil
        var ratingDiagnostic: String?
        if case .movie = playback.content {
            let omdbStatus: String
            switch ratingResult {
            case .success(.some): omdbStatus = "IMDb rating available"
            case .success(.none):
                if credentials.omdbKey.isEmpty { omdbStatus = "No OMDb key configured" }
                else if playback.imdbID == nil { omdbStatus = "No IMDb ID for this movie" }
                else { omdbStatus = "OMDb returned no usable IMDb rating" }
            case .failure(let error):
                switch error {
                case OMDbFailure.http(let status): omdbStatus = "OMDb request failed (HTTP \(status))"
                case OMDbFailure.rejected: omdbStatus = "OMDb rejected the rating request"
                default: omdbStatus = "OMDb request failed: " + DiagnosticLog.reason(error)
                }
            }
            if imdb != nil { ratingDiagnostic = "Using IMDb rating" }
            else if fallback != nil { ratingDiagnostic = omdbStatus + ". Using TMDB rating." }
            else { ratingDiagnostic = omdbStatus + ". TMDB rating unavailable." }
        }
        return MediaMetadata(imdbRating: imdb, tmdbRating: fallback, title: tmdb?.title,
                             episodeTitle: tmdb?.episodeTitle, assets: tmdb?.assets,
                             refreshAfter: refreshAfter, artworkIssue: artworkIssue,
                             ratingDiagnostic: ratingDiagnostic)
    }

    private func imdbRating(for playback: Playback) async throws -> Double? {
        guard case .movie = playback.content, let imdbID = playback.imdbID, !credentials.omdbKey.isEmpty else {
            return nil
        }
        var url = URLComponents(string: "https://www.omdbapi.com/")!
        url.queryItems = [.init(name: "apikey", value: credentials.omdbKey), .init(name: "i", value: imdbID)]
        let movie = try await fetch(OMDbMovie.self, request: URLRequest(url: url.url!, timeoutInterval: 5))
        guard movie.Response == "True" else { throw OMDbFailure.rejected }
        return movie.imdbRating.flatMap { Double($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
            .flatMap { (1...10).contains($0) ? $0 : nil }
    }

    private func tmdbMetadata(for playback: Playback) async throws
        -> (assets: DiscordActivity.Assets?, title: String?, episodeTitle: String?, rating: Double?)? {
        guard !tmdbKey.isEmpty else { return nil }
        switch playback.content {
        case .movie:
            let movie: TMDBMovie
            if let id = playback.tmdbID {
                movie = try await fetch(TMDBMovie.self, request: tmdbRequest("movie/\(id)"))
            } else if let imdbID = playback.imdbID, imdbID.wholeMatch(of: /tt[0-9]+/) != nil {
                let match = try await fetch(TMDBFind.self, request: tmdbRequest("find/\(imdbID)", imdbLookup: true))
                guard let result = match.movie_results.first else { throw ArtworkFailure.unavailable }
                movie = result
            } else {
                throw ArtworkFailure.missingID
            }
            let assets = imageURL(movie.poster_path).map { DiscordActivity.Assets(large_image: $0, small_image: "play") }
            let rating = (movie.vote_count ?? 0) > 0
                ? movie.vote_average.flatMap { $0 > 0 && $0 <= 10 ? $0 : nil } : nil
            return (assets, movie.title, nil, rating)
        case let .episode(season, number, _):
            guard let id = playback.tmdbID else { throw ArtworkFailure.missingID }
            async let show = try? fetch(TMDBShow.self, request: tmdbRequest("tv/\(id)"))
            let season = try await fetch(TMDBSeason.self, request: tmdbRequest("tv/\(id)/season/\(season)"))
            let episode = season.episodes.first { $0.episode_number == number }
            let poster = imageURL(season.poster_path)
            let still = imageURL(episode?.still_path)
            let assets = (poster ?? still).map { _ in
                DiscordActivity.Assets(large_image: poster, small_image: still ?? "play")
            }
            return (assets, await show?.name, episode?.name, nil)
        }
    }

    private func tmdbRequest(_ path: String, imdbLookup: Bool = false) -> URLRequest {
        var url = URLComponents(string: "https://api.themoviedb.org/3/\(path)")!
        url.queryItems = [.init(name: "language", value: language)]
        if imdbLookup { url.queryItems?.append(.init(name: "external_source", value: "imdb_id")) }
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
            guard request.url?.host == "api.themoviedb.org" else { throw OMDbFailure.http(response.statusCode) }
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
