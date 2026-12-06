import Foundation

struct MediaMetadata: Sendable {
    let imdbRating: Double?
    let assets: DiscordActivity.Assets?
    let refreshAfter: TimeInterval
}

struct MediaMetadataClient: Sendable {
    struct Credentials: Codable, Sendable {
        static let account = "Media metadata"
        var omdbKey = ""
        var tmdbKey = ""
    }

    private struct OMDbMovie: Decodable {
        let imdbRating: String?
        let Response: String
    }

    private struct TMDBMovie: Decodable {
        let poster_path: String?
    }

    private struct TMDBSeason: Decodable {
        struct Episode: Decodable {
            let episode_number: Int
            let still_path: String?
        }

        let poster_path: String?
        let episodes: [Episode]
    }

    let credentials: Credentials
    var session: URLSession = .shared

    func lookup(_ playback: Playback) async -> MediaMetadata {
        async let rating = Result { try await imdbRating(for: playback) }
        async let assets = Result { try await artwork(for: playback) }
        let (ratingResult, assetResult) = await (rating, assets)
        var refreshAfter = 6.0 * 60 * 60
        if case .failure = ratingResult { refreshAfter = 60 }
        if case .failure = assetResult { refreshAfter = 60 }
        return MediaMetadata(imdbRating: try? ratingResult.get(), assets: try? assetResult.get(),
                             refreshAfter: refreshAfter)
    }

    private func imdbRating(for playback: Playback) async throws -> Double? {
        guard case .movie = playback.content, let imdbID = playback.imdbID, !credentials.omdbKey.isEmpty else {
            return nil
        }
        var url = URLComponents(string: "https://www.omdbapi.com/")!
        url.queryItems = [.init(name: "apikey", value: credentials.omdbKey), .init(name: "i", value: imdbID)]
        let movie = try await fetch(OMDbMovie.self, from: url.url!)
        guard movie.Response == "True" else { throw URLError(.cannotParseResponse) }
        return movie.imdbRating.flatMap(Double.init)
    }

    private func artwork(for playback: Playback) async throws -> DiscordActivity.Assets? {
        guard let id = playback.tmdbID, !credentials.tmdbKey.isEmpty else { return nil }
        switch playback.content {
        case .movie:
            let movie = try await fetch(TMDBMovie.self, from: tmdbURL("movie/\(id)"))
            return .init(large_image: imageURL(movie.poster_path) ?? "trakt", small_image: "play")
        case let .episode(season, number, _):
            let season = try await fetch(TMDBSeason.self, from: tmdbURL("tv/\(id)/season/\(season)"))
            let episode = season.episodes.first { $0.episode_number == number }
            return .init(large_image: imageURL(season.poster_path) ?? "trakt",
                         small_image: imageURL(episode?.still_path) ?? "play")
        }
    }

    private func tmdbURL(_ path: String) -> URL {
        var url = URLComponents(string: "https://api.themoviedb.org/3/\(path)")!
        url.queryItems = [.init(name: "api_key", value: credentials.tmdbKey)]
        return url.url!
    }

    private func imageURL(_ path: String?) -> String? {
        guard let path, path.hasPrefix("/") else { return nil }
        return "https://image.tmdb.org/t/p/w500" + path
    }

    private func fetch<Value: Decodable>(_ type: Value.Type, from url: URL) async throws -> Value {
        let request = URLRequest(url: url, timeoutInterval: 5)
        let (data, response) = try await session.data(for: request)
        guard let response = response as? HTTPURLResponse, response.statusCode == 200 else {
            throw URLError(.badServerResponse)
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
