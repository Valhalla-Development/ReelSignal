import Foundation

enum PlaybackSource: String, CaseIterable {
    case plex = "Plex"
    case jellyfin = "Jellyfin"
    case trakt = "Trakt"

    static func preferredPlayback(from playback: [Self: Playback], selected: Self?) -> Playback? {
        if let selected { return playback[selected] }
        return allCases.lazy.compactMap { playback[$0] }.first
    }
}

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

    func discordActivity(rating: Double? = nil, assets: DiscordActivity.Assets? = nil,
                         ratingIsTMDB: Bool = false) -> DiscordActivity {
        let timestamps = DiscordActivity.Timestamps(start: startedAt, end: endsAt)
        let fallbackImage = switch linkService {
        case "Jellyfin": "https://raw.githubusercontent.com/jellyfin/jellyfin-ux/master/logos/PNG-4x/jellyfin-icon--color-on-dark.png"
        case "Plex": "https://www.plex.tv/wp-content/themes/plex/assets/img/favicons/plex-192.png"
        default: "trakt"
        }
        let artwork = DiscordActivity.Assets(
            large_image: assets?.large_image ?? fallbackImage,
            small_image: assets?.small_image ?? "play"
        )
        switch content {
        case .movie:
            return .movie(title: title, year: year, rating: rating, timestamps: timestamps, assets: artwork, link: link,
                          linkService: linkService, ratingIsTMDB: ratingIsTMDB)
        case let .episode(season, number, episodeTitle):
            return .episode(show: title, year: year, season: season, number: number, title: episodeTitle ?? "",
                            timestamps: timestamps, assets: artwork, link: link, linkService: linkService)
        }
    }
}
