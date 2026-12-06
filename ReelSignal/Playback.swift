import Foundation

struct Playback: Equatable, Sendable {
    enum Content: Equatable, Sendable {
        case movie
        case episode(season: Int, number: Int, title: String?)
    }

    let title: String
    let year: Int?
    let imdbID: String?
    let tmdbID: Int?
    let content: Content
    let link: URL
    let startedAt: Date
    let endsAt: Date

    func discordActivity(rating: Double? = nil, assets: DiscordActivity.Assets? = nil) -> DiscordActivity {
        let timestamps = DiscordActivity.Timestamps(start: startedAt, end: endsAt)
        let artwork = assets ?? DiscordActivity.Assets(large_image: "trakt", small_image: "play")
        switch content {
        case .movie:
            return .movie(title: title, year: year, rating: rating, timestamps: timestamps, assets: artwork, link: link)
        case let .episode(season, number, episodeTitle):
            return .episode(show: title, year: year, season: season, number: number, title: episodeTitle ?? "",
                            timestamps: timestamps, assets: artwork, link: link)
        }
    }
}
