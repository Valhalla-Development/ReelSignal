import Foundation

final class MetadataProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let url = request.url!
        let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let payload: String
        let status: Int
        switch (url.host, url.path) {
        case ("www.omdbapi.com", "/"):
            let key = query.first { $0.name == "apikey" }?.value
            precondition(query.contains(.init(name: "i", value: "tt0910970")))
            switch key {
            case "fixture-rating":
                status = 200
                payload = #"{"imdbRating":"8.4","Response":"True"}"#
            case "empty-rating":
                status = 200
                payload = #"{"imdbRating":"","Response":"True"}"#
            case "failed-rating":
                status = 503
                payload = "{}"
            default: preconditionFailure("Unexpected OMDb credential")
            }
        case ("api.themoviedb.org", "/3/movie/10681"):
            let authorization = request.value(forHTTPHeaderField: "Authorization")
            if authorization != nil {
                precondition(authorization == "Bearer fixture.read.token" && !query.contains(where: { $0.name == "api_key" }))
                status = 200
            } else if query.contains(.init(name: "api_key", value: "invalid-key")) {
                status = 401
            } else {
                precondition(query.contains(.init(name: "api_key", value: "fixture-artwork")))
                status = 200
            }
            precondition(query.contains(.init(name: "language", value: "fr-FR")))
            payload = #"{"poster_path":"/movie.jpg","title":"Film traduit","vote_average":7.6,"vote_count":1200}"#
        case ("api.themoviedb.org", "/3/movie/200"):
            status = 200
            payload = #"{"vote_average":0,"vote_count":0}"#
        case ("api.themoviedb.org", "/3/find/tt0910970"):
            precondition(query.contains(.init(name: "external_source", value: "imdb_id")))
            status = 200
            payload = #"{"movie_results":[{"vote_average":7.5,"vote_count":14}]}"#
        case ("api.themoviedb.org", "/3/tv/100"):
            status = 200
            payload = #"{"name":"Série traduite"}"#
        case ("api.themoviedb.org", "/3/tv/100/season/1"):
            status = 200
            payload = #"{"poster_path":"/season.jpg","episodes":[{"episode_number":1,"name":"Épisode traduit","still_path":"/still.jpg"}]}"#
        case ("api.themoviedb.org", "/3/tv/100/season/2"):
            status = 200
            payload = #"{"episodes":[{"episode_number":1,"still_path":"/still.jpg"}]}"#
        default:
            status = 500
            payload = "{}"
        }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(payload.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

@main
struct MetadataCheck {
    static func main() async {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MetadataProtocol.self]
        let movies = MediaMetadataClient(credentials: .init(omdbKey: "fixture-rating", tmdbKey: "fixture-artwork"),
                                         session: URLSession(configuration: config), language: "fr-FR")
        let movie = playback(.movie, id: 10681)
        let metadata = await movies.lookup(movie)
        precondition(movie.discordActivity(rating: metadata.imdbRating).state == "⭐ 8.4")
        precondition(metadata.tmdbRating == nil)
        precondition(metadata.assets?.large_image?.hasSuffix("/movie.jpg") == true)
        precondition(metadata.assets?.small_image == "play")
        precondition(movie.localized(using: metadata).title == "Film traduit")

        let episode = await movies.lookup(playback(.episode(season: 1, number: 1, title: "Pilot"), id: 100))
        precondition(episode.imdbRating == nil)
        precondition(episode.title == "Série traduite" && episode.episodeTitle == "Épisode traduit")
        precondition(episode.assets?.large_image?.hasSuffix("/season.jpg") == true)
        precondition(episode.assets?.small_image?.hasSuffix("/still.jpg") == true)
        let withoutStill = await movies.lookup(playback(.episode(season: 1, number: 2, title: "Next"), id: 100))
        precondition(withoutStill.assets?.large_image?.hasSuffix("/season.jpg") == true)
        precondition(withoutStill.assets?.small_image == "play")

        let withoutPoster = await movies.lookup(playback(.episode(season: 2, number: 1, title: "Return"), id: 100))
        precondition(withoutPoster.assets?.large_image == nil)
        var jellyfinEpisode = playback(.episode(season: 2, number: 1, title: "Return"), id: 100)
        jellyfinEpisode.linkService = "Jellyfin"
        let jellyfinArtwork = jellyfinEpisode.discordActivity(assets: withoutPoster.assets).assets
        precondition(jellyfinArtwork?.large_image?.hasSuffix("jellyfin-icon--color-on-dark.png") == true)
        precondition(jellyfinArtwork?.small_image == withoutPoster.assets?.small_image)
        precondition(jellyfinEpisode.discordActivity(assets: episode.assets).assets == episode.assets)
        precondition(withoutPoster.assets?.small_image?.hasSuffix("/still.jpg") == true)

        var jellyfinMovie = movie
        jellyfinMovie.linkService = "Jellyfin"
        precondition(jellyfinMovie.discordActivity().assets?.large_image == jellyfinArtwork?.large_image)
        precondition(movie.discordActivity().assets?.large_image == "trakt")
        var plexMovie = movie
        plexMovie.linkService = "Plex"
        precondition(plexMovie.discordActivity().assets?.large_image?.hasSuffix("/plex-192.png") == true)
        precondition(plexMovie.discordActivity(assets: metadata.assets).assets == metadata.assets)

        let fallback = await movies.lookup(playback(.movie, id: 999))
        precondition(fallback.imdbRating == 8.4 && fallback.assets == nil && fallback.refreshAfter == 60)
        precondition(movie.localized(using: fallback).title == movie.title)
        let defaults = MediaMetadataClient(credentials: .init())
        let disabled = await defaults.lookup(movie)
        precondition(disabled.imdbRating == nil && disabled.assets == nil && disabled.artworkIssue == nil)
        for credential in ["fixture.read.token", "Bearer fixture.read.token"] {
            let readToken = MediaMetadataClient(credentials: .init(tmdbKey: credential),
                                                session: URLSession(configuration: config), language: "fr-FR")
            let tokenMetadata = await readToken.lookup(movie)
            precondition(tokenMetadata.assets?.large_image?.hasSuffix("/movie.jpg") == true)
            precondition(tokenMetadata.artworkIssue == nil)
        }
        let bundled = MediaMetadataClient(credentials: .init(), defaultTMDBKey: "fixture-artwork",
                                          session: URLSession(configuration: config), language: "fr-FR")
        let bundledMetadata = await bundled.lookup(movie)
        precondition(bundledMetadata.assets != nil && bundledMetadata.imdbRating == nil)
        precondition(bundledMetadata.tmdbRating == 7.6)
        let unrated = await bundled.lookup(playback(.movie, id: 200))
        precondition(unrated.rating == nil)
        let imdbOnly = await bundled.lookup(playback(.movie, id: nil))
        precondition(imdbOnly.tmdbRating == 7.5)
        for key in ["empty-rating", "failed-rating"] {
            let client = MediaMetadataClient(credentials: .init(omdbKey: key, tmdbKey: "fixture-artwork"),
                                             session: URLSession(configuration: config), language: "fr-FR")
            let details = await client.lookup(movie)
            precondition(details.imdbRating == nil && details.tmdbRating == 7.6)
            precondition(movie.discordActivity(rating: details.rating,
                                                ratingIsTMDB: details.tmdbRating != nil).state == "⭐ 7.6 · TMDB")
            if key == "failed-rating" { precondition(details.refreshAfter == 60) }
        }

        let invalid = MediaMetadataClient(credentials: .init(tmdbKey: "invalid-key"), defaultTMDBKey: "fixture-artwork",
                                          session: URLSession(configuration: config), language: "fr-FR")
        let denied = await invalid.lookup(movie)
        precondition(denied.assets == nil && denied.artworkIssue?.contains("rejected") == true)
        print("Metadata fixtures passed: movie and TV artwork, TMDB credentials, IMDb priority, rating fallback and unrated movies")
    }

    static func playback(_ content: Playback.Content, id: Int?) -> Playback {
        Playback(title: "Fixture", year: 2026, imdbID: "tt0910970", tmdbID: id, content: content,
                 link: URL(string: "https://trakt.tv")!, startedAt: .now, endsAt: .now.addingTimeInterval(60))
    }
}
