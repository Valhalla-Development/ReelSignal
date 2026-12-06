import Foundation
import os

final class FixtureProtocol: URLProtocol, @unchecked Sendable {
    private static let attempts = OSAllocatedUnfairLock(initialState: 0)

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let url = request.url!
        if url.path == "/users/me/watching" { precondition(url.query == "extended=full") }
        let token = request.value(forHTTPHeaderField: "Authorization")
        let future = Date.now.addingTimeInterval(120).formatted(Date.ISO8601FormatStyle(includingFractionalSeconds: true))
        let past = Date.now.addingTimeInterval(-120).ISO8601Format()
        let common = #""started_at":"\#(past)","expires_at":"\#(future)","#
        let status: Int
        let payload: String
        switch (url.path, token) {
        case ("/oauth/token", nil):
            precondition(url.host == "auth.trakt.tv" && request.httpMethod == "POST")
            status = 200
            payload = #"{"access_token":"movie","refresh_token":"fixture","expires_in":600,"created_at":1700000000}"#
        case ("/users/me/watching", "Bearer movie"):
            precondition(request.value(forHTTPHeaderField: "trakt-api-key") == "fixture")
            status = 200
            payload = "{" + common + #""movie":{"title":"WALL·E","year":2008,"runtime":98,"ids":{"trakt":475,"slug":"wall-e-2008","imdb":"tt0910970","tmdb":10681}}}"#
        case ("/users/me/watching", "Bearer tv"):
            status = 200
            payload = "{" + common + #""show":{"title":"Severance","year":2022,"runtime":50,"ids":{"slug":"severance"}},"episode":{"title":"Good News About Hell","season":1,"number":1,"runtime":32}}"#
        case ("/users/me/watching", "Bearer transient"):
            status = Self.attempts.withLock { attempts in
                attempts += 1
                return attempts == 1 ? 503 : 204
            }
            payload = ""
        case ("/users/me/watching", "Bearer expired"):
            status = 401
            payload = "{}"
        case ("/users/me/watching", "Bearer limited"):
            status = 429
            payload = "{}"
        default:
            status = 204
            payload = ""
        }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: status == 429 ? ["Retry-After": "75"] : nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(payload.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

@main
struct TraktCheck {
    static func main() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [FixtureProtocol.self]
        let trakt = TraktClient(clientID: "fixture", session: URLSession(configuration: config))
        let auth = TraktClient.SignIn()
        let query = URLComponents(url: auth.url(clientID: trakt.clientID), resolvingAgainstBaseURL: false)!.queryItems!
        let state = query.first { $0.name == "state" }!.value!
        precondition(query.contains(.init(name: "code_challenge_method", value: "S256")))
        let code = try auth.code(from: URL(string: "reelsignal://trakt?state=\(state)&code=fixture")!)
        precondition(code == "fixture")
        do {
            _ = try auth.code(from: URL(string: "reelsignal://trakt?state=wrong&code=fixture")!)
            fatalError("An invalid state was accepted")
        } catch TraktClient.SignInError.invalidCallback {}

        let token = try await trakt.signIn(code: code, verifier: auth.verifier)
        let movie = try await trakt.watching(using: token)!
        precondition(movie.discordActivity(rating: 8.4).details == "WALL·E (2008)")
        precondition(movie.discordActivity(rating: 8.4).state == "⭐ 8.4")
        precondition(movie.endsAt.timeIntervalSince(movie.startedAt) == 98 * 60)
        precondition(movie.imdbID == "tt0910970")
        let episode = try await trakt.watching(using: makeToken("tv"))!
        precondition(episode.discordActivity().state == "S1 E1 · Good News About Hell")
        precondition(episode.endsAt.timeIntervalSince(episode.startedAt) == 32 * 60)
        precondition(episode.link.path == "/shows/severance/seasons/1/episodes/1")
        let sources: [PlaybackSource: Playback] = [.plex: movie, .trakt: episode]
        precondition(PlaybackSource.preferredPlayback(from: sources, selected: nil) == movie)
        precondition(PlaybackSource.preferredPlayback(from: sources, selected: .trakt) == episode)
        precondition(PlaybackSource.preferredPlayback(from: sources, selected: .jellyfin) == nil)
        let idle = try await trakt.watching(using: makeToken("idle"))
        precondition(idle == nil)
        do {
            _ = try await trakt.watching(using: makeToken("limited"))
            fatalError("The client ignored a rate limit")
        } catch let error as TraktClient.Failure {
            precondition(error.status == 429 && error.retryAfter == 75)
        }
        let recovered = try await trakt.watching(using: makeToken("transient"))
        precondition(recovered == nil)
        do {
            _ = try await trakt.watching(using: makeToken("expired"))
            fatalError("An expired token was accepted")
        } catch let error as TraktClient.Failure {
            precondition(error.needsSignIn)
        }
        print("Trakt fixtures passed: PKCE, movie, TV, idle, retry, expired sign-in and rate limit")
    }

    static func makeToken(_ label: String) -> TraktClient.Token {
        .init(access_token: label, refresh_token: "fixture", expires_in: 600, created_at: 1700000000)
    }
}
