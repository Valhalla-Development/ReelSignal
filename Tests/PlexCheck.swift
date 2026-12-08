import Foundation

final class PlexProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let url = request.url!
        let token = request.value(forHTTPHeaderField: "X-Plex-Token")
        precondition(request.value(forHTTPHeaderField: "Accept") == "application/json")
        precondition(url.query?.contains("X-Plex-Token") != true)
        var status = 200
        let payload: String
        switch (url.path, token) {
        case ("/status/sessions", "invalid"):
            status = 401
            payload = "{}"
        case ("/status/sessions", "fixture"):
            payload = """
            {"MediaContainer":{"Metadata":[
              {"type":"movie","title":"Unclaimed session","duration":60000,"viewOffset":10000,
               "User":{},"Player":{"state":"playing"}},
              {"type":"movie","title":"Other user","duration":60000,"viewOffset":10000,
               "User":{"title":"other"},"Player":{"state":"playing"}},
              {"type":"movie","title":"Paused","duration":60000,"viewOffset":10000,
               "User":{"title":"viewer"},"Player":{"state":"paused"}},
              {"type":"episode","title":"Pilot","grandparentTitle":"Example Show",
               "parentIndex":1,"index":2,"ratingKey":"200","grandparentRatingKey":"100",
               "duration":60000,"viewOffset":10000,"User":{"title":"viewer"},
               "Player":{"state":"playing"}}
            ]}}
            """
        case ("/library/metadata/100", "fixture"):
            precondition(url.query == "includeGuids=1")
            payload = #"{"MediaContainer":{"Metadata":[{"Guid":[{"id":"tmdb://10"}]}]}}"#
        case ("/status/sessions", "idle"):
            payload = #"{"MediaContainer":{"size":0}}"#
        default:
            fatalError("Unexpected Plex fixture request")
        }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(payload.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

@main
struct PlexCheck {
    static func main() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [PlexProtocol.self]
        let session = URLSession(configuration: config)
        let credentials = try PlexClient.Credentials(server: "http://plex.local:32400", token: "fixture", username: "Viewer")
        let plex = PlexClient(credentials: credentials, session: session)
        let playback = try await plex.watching()!
        precondition(playback.title == "Example Show")
        precondition(playback.content == .episode(season: 1, number: 2, title: "Pilot"))
        precondition(playback.tmdbID == 10)
        precondition(abs(playback.endsAt.timeIntervalSince(playback.startedAt) - 60) < 0.01)
        precondition(abs(playback.endsAt.timeIntervalSinceNow - 50) < 2)
        precondition(playback.discordActivity().buttons.first?.label == "View on Plex")

        let idleCredentials = try PlexClient.Credentials(server: "https://plex.example", token: "idle", username: "viewer")
        let idle = try await PlexClient(credentials: idleCredentials, session: session).watching()
        precondition(idle == nil)

        let invalid = try PlexClient.Credentials(server: "https://plex.example", token: "invalid", username: "viewer")
        do {
            _ = try await PlexClient(credentials: invalid, session: session).watching()
            fatalError("Invalid Plex credentials were accepted")
        } catch PlexClient.Failure.unauthorized {}
        print("Plex fixtures passed: session filtering, progress, metadata, idle and authorization")
    }
}
