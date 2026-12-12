import Foundation

struct DiscordActivity: Encodable, Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case movie, episode
    }

    struct Timestamps: Encodable, Equatable, Sendable {
        let start: Int
        let end: Int

        init(start: Date, end: Date) {
            self.start = Int(start.timeIntervalSince1970)
            self.end = Int(end.timeIntervalSince1970)
        }
    }

    struct Assets: Encodable, Equatable, Sendable {
        let large_image: String?
        let small_image: String?
    }

    struct Button: Encodable, Equatable, Sendable {
        let label: String
        let url: URL
    }

    let kind: Kind
    let details: String
    let state: String?
    let timestamps: Timestamps
    let assets: Assets?
    let buttons: [Button]

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(3, forKey: .type)
        try container.encode(2, forKey: .status_display_type)
        try container.encode(details, forKey: .details)
        try container.encodeIfPresent(state, forKey: .state)
        try container.encode(timestamps, forKey: .timestamps)
        try container.encodeIfPresent(assets, forKey: .assets)
        try container.encode(buttons, forKey: .buttons)
    }

    private enum CodingKeys: CodingKey {
        case type, status_display_type, details, state, timestamps, assets, buttons
    }

    static func movie(
        title: String, year: Int?, rating: Double?, timestamps: Timestamps, assets: Assets?, link: URL, linkService: String = "Trakt", ratingIsTMDB: Bool = false
    ) -> Self {
        let state = rating.flatMap { (0...10).contains($0) ? $0 : nil }
            .map { "⭐ " + String(format: "%.1f", locale: Locale(identifier: "en_US_POSIX"), $0) + (ratingIsTMDB ? " · TMDB" : "") }
        return Self(kind: .movie, details: titleWithYear(title, year), state: state, timestamps: timestamps,
                    assets: assets, buttons: [Button(label: "View on \(linkService)", url: link)])
    }

    static func episode(
        show: String, year: Int?, season: Int, number: Int, title: String,
        timestamps: Timestamps, assets: Assets?, link: URL, linkService: String = "Trakt"
    ) -> Self {
        let episode = "S\(season) E\(number)"
        let state = title.isEmpty ? episode : "\(episode) · \(title)"
        return Self(kind: .episode, details: titleWithYear(show, year), state: state,
             timestamps: timestamps, assets: assets, buttons: [Button(label: "View on \(linkService)", url: link)])
    }

    private static func titleWithYear(_ title: String, _ year: Int?) -> String {
        guard let year else { return title }
        return "\(title) (\(year))"
    }
}
