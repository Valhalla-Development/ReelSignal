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
    var linkService = "Trakt"
    var sourceItemID: String?

    var metadataKey: String {
        link.absoluteString + "#" + (sourceItemID ?? (linkService == "Trakt" ? "" : "\(title)|\(content)"))
    }

    func localized(using metadata: MediaMetadata) -> Playback {
        let localizedContent: Content = switch content {
        case .movie: .movie
        case let .episode(season, number, title):
            .episode(season: season, number: number, title: translated(metadata.episodeTitle) ?? title)
        }
        return Playback(title: translated(metadata.title) ?? title, year: year, imdbID: imdbID, tmdbID: tmdbID,
                        content: localizedContent, link: link, startedAt: startedAt, endsAt: endsAt, linkService: linkService, sourceItemID: sourceItemID)
    }

    private func translated(_ value: String?) -> String? {
        guard let value, !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return value
    }

    func discordActivity(rating: Double? = nil, assets: DiscordActivity.Assets? = nil) -> DiscordActivity {
        let timestamps = DiscordActivity.Timestamps(start: startedAt, end: endsAt)
        let artwork = assets ?? DiscordActivity.Assets(large_image: "trakt", small_image: "play")
        switch content {
        case .movie:
            return .movie(title: title, year: year, rating: rating, timestamps: timestamps, assets: artwork, link: link, linkService: linkService)
        case let .episode(season, number, episodeTitle):
            return .episode(show: title, year: year, season: season, number: number, title: episodeTitle ?? "",
                            timestamps: timestamps, assets: artwork, link: link, linkService: linkService)
        }
    }
}
