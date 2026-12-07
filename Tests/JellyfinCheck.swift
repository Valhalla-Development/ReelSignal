import Foundation

final class JellyfinProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let url = request.url!
        let path = url.path
        let authorization = request.value(forHTTPHeaderField: "Authorization") ?? ""
        precondition(authorization.contains("DeviceId=\"fixture-device\""))
        var status = 200
        let payload: String
        switch path {
        case "/jellyfin/QuickConnect/Initiate":
            if url.host == "legacy.example", request.httpMethod == "POST" {
                status = 405
                payload = "{}"
            } else {
                precondition(request.httpMethod == (url.host == "legacy.example" ? "GET" : "POST"))
                precondition(!authorization.contains("Token="))
                payload = #"{"Code":"123456","Secret":"fixture-secret"}"#
            }
        case "/jellyfin/QuickConnect/Connect":
            switch url.query {
            case "Secret=fixture-secret": payload = #"{"Authenticated":true}"#
            case "Secret=pending": payload = #"{"Authenticated":false}"#
            default:
                status = 404
                payload = "{}"
            }
        case "/jellyfin/Users/AuthenticateWithQuickConnect":
            precondition(request.httpMethod == "POST")
            payload = #"{"AccessToken":"fixture-token","User":{"Id":"viewer"}}"#
        case "/jellyfin/Users/AuthenticateByName":
            precondition(request.httpMethod == "POST")
            precondition(!authorization.contains("Token="))
            precondition(request.value(forHTTPHeaderField: "Content-Type") == "application/json")
            status = url.host == "denied.example" ? 401 : 200
            payload = #"{"AccessToken":"fixture-token","User":{"Id":"viewer"}}"#
        case "/jellyfin/Sessions":
            precondition(authorization.contains("Token=\"fixture-token\""))
            payload = """
            [
              {"UserId":"other","NowPlayingItem":{"Name":"Wrong user","Type":"Movie","RunTimeTicks":600000000},
               "PlayState":{"IsPaused":false,"PositionTicks":100000000}},
              {"UserId":"viewer","NowPlayingItem":{"Name":"Paused","Type":"Movie","RunTimeTicks":600000000},
               "PlayState":{"IsPaused":true,"PositionTicks":100000000}},
              {"UserId":"viewer","NowPlayingItem":{"Id":"ab12","Name":"Pilot","Type":"Episode","SeriesId":"aa11",
               "SeriesName":"Fixture Show","IndexNumber":2,"ParentIndexNumber":1,"RunTimeTicks":600000000},
               "PlayState":{"IsPaused":false,"PositionTicks":100000000}}
            ]
            """
        case "/jellyfin/Items":
            precondition(url.query == "ids=aa11&fields=ProviderIds")
            payload = #"{"Items":[{"ProviderIds":{"Tmdb":"10"}}]}"#
        default:
            fatalError("Unexpected Jellyfin fixture route")
        }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(payload.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

@main
struct JellyfinCheck {
    static func main() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [JellyfinProtocol.self]
        let session = URLSession(configuration: configuration)
        let client = try JellyfinClient(server: " jellyfin.example:9443/jellyfin ", deviceID: "fixture-device", session: session)
        let challenge = try await client.initiate()
        precondition(challenge.Code == "123456")
        let pending = try await client.check(.init(Code: "111111", Secret: "pending"))
        precondition(!pending)
        do {
            _ = try await client.check(.init(Code: "222222", Secret: "expired"))
            fatalError("An expired code was accepted")
        } catch JellyfinClient.Failure.expired {}
        let approved = try await client.check(challenge)
        precondition(approved)
        let credentials = try await client.authenticate(challenge)
        precondition(credentials.server.absoluteString == "https://jellyfin.example:9443/jellyfin")
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let account = JellyfinClient.Credentials.account
        try CredentialStore(directory: directory).save(credentials, account: account)
        let restored = try CredentialStore(directory: directory).load(JellyfinClient.Credentials.self, account: account)!
        precondition(restored.server == credentials.server && restored.deviceID == credentials.deviceID)
        let playback = try await JellyfinClient(credentials: restored, session: session).watching()!
        precondition(playback.title == "Fixture Show")
        precondition(playback.content == .episode(season: 1, number: 2, title: "Pilot"))
        precondition(playback.tmdbID == 10 && playback.link.fragment == "/details?id=ab12")
        precondition(abs(playback.endsAt.timeIntervalSince(playback.startedAt) - 60) < 0.01)
        precondition(abs(playback.endsAt.timeIntervalSinceNow - 50) < 2)

        let passwordCredentials = try await client.authenticate(username: "viewer", password: "fixture-password")
        precondition(passwordCredentials.accessToken == credentials.accessToken)
        precondition(passwordCredentials.userID == credentials.userID)
        do {
            let denied = try JellyfinClient(server: "denied.example/jellyfin", deviceID: "fixture-device", session: session)
            _ = try await denied.authenticate(username: "viewer", password: "wrong")
            fatalError("Rejected Jellyfin password was accepted")
        } catch JellyfinClient.Failure.unauthorized {}

        let legacy = try JellyfinClient(server: "https://legacy.example/jellyfin", deviceID: "fixture-device", session: session)
        let legacyChallenge = try await legacy.initiate()
        precondition(legacyChallenge.Code == challenge.Code)
        print("Jellyfin fixtures passed: password sign-in, Quick Connect, expiration, saved session restoration, playback filtering, metadata and progress")
    }
}
