import Foundation

enum DiscordApplication {
    // These public IDs retain the existing movie and TV application names and artwork in Discord.
    static let movieID = "1441542175253860394"
    static let seriesID = "1441552674704068638"

    static func id(for kind: DiscordActivity.Kind, movie: String, series: String) -> String {
        switch kind {
        case .movie: movie.trimmingCharacters(in: .whitespacesAndNewlines)
        case .episode: series.trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }
}
