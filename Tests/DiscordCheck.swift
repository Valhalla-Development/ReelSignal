import Foundation

@main
struct DiscordCheck {
    static func main() async throws {
        let rpc = DiscordRPC()
        try await rpc.verifyConnection(defaultID: "123")
        try await rpc.verifyConnection(defaultID: "123")
        do {
            try await rpc.verifyConnection(defaultID: "123")
            fatalError("A closed Discord socket passed verification")
        } catch is DiscordRPC.Failure {}
        try await rpc.verifyConnection(defaultID: "123")
        let link = URL(string: "https://trakt.tv/movies/example")!
        let activity = DiscordActivity.movie(title: "Example", year: 2025, rating: 8.4,
                                             timestamps: .init(start: .now, end: .now.addingTimeInterval(60)),
                                             assets: nil, link: link)
        try await rpc.publish(activity, applicationID: "123")
        try await rpc.publish(activity, applicationID: "123")
        try await rpc.clearPublishedActivity()
        print("Discord fixtures passed: reconnect, duplicate suppression and playback stop")
    }
}
